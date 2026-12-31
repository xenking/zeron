-- A marker only positions an attachment already bound to this row. Previews
-- use the journal handle, never a name or path found in message text.
local FileIcon = require("@ds/file_icons")
local Icon = require("@ds/icon")
local Markdown = require("@ds/markdown")
local Preview = require("@app/screens/chat/media_preview")
local desktop = ui.shared("astra", {})
local M = {}

function M.project(row, token, session)
	local entries, files, key = {}, {}, { token, session, row.id }
	local function add(item, marker)
		table.insert(entries, { marker = marker, kind = item.kind or marker, name = item.name,
			src = item.src, ordinal = item.ordinal, tool = item.tool == true })
		table.insert(key, (if item.tool then "t" else "") .. marker .. "/" .. (item.src or ("pending:" .. item.name)) .. "/" .. item.ordinal)
	end
	for _, image in ipairs(row.images or {}) do
		if image.video then
			table.insert(files, { kind = "file", name = image.name })
		else
			add(image, "image")
		end
	end
	for _, file in ipairs((row.detail or {}).files or {}) do add(file, "file") end
	local media = if #entries > 0 then {
		key = table.concat(key, "."), token = token, session = session, entries = entries,
	} else nil
	return media, if #files > 0 then files else nil
end

local function galleryItems(media, entries)
	local function valid(s)
		return s.token == media.token and not s.managed and s.j and s.j.online and s.j.session_id == media.session
	end
	local items, index = {}, {}
	for _, item in ipairs(entries) do
		if not item.src then continue end
		index[item] = #items + 1
		table.insert(items, { kind = item.kind, name = item.name, token = media.token, valid = valid,
			read = function(thumb)
				if item.marker == "file" then
					return ui.call("astra.history_file", {
						token = media.token, session = media.session, src = item.src, thumbnail = thumb,
					})
				end
				return ui.call("astra.history_image", {
					token = media.token, session = media.session, src = item.src, thumb = thumb,
				})
			end })
	end
	return { items = items, index = index }
end

local function replyPicture(item)
	local svg, gone = ui.use_state(nil), false
	if item and item.valid(desktop:peek()) then
		ui.on_cleanup(function() gone = true end)
		item.read(true):after(function(result)
			if not gone and item.valid(desktop:peek()) and result and result.svg then svg:set(result.svg) end
		end, function() end)
	end
	return ui.presence(function() return svg:get() or "" end, function(code)
		if code == "" then return Icon { name = "gallery", size = 16, color = "$text.secondary" } end
		return ui.svg { code = code, w_full = true, h_full = true }
	end, { w_full = true, h_full = true, items = "center", justify = "center" })
end

local function tile(pictures, image, gallery, inline)
	local items, i = gallery.items, gallery.index[image]
	local reply = image.marker == "file"
	if not i or (reply and image.kind ~= "image") then
		local props = {
			max_w = "100%", min_w = 0, h = 26, px = "$space.2", rounded = "$radius.md",
			bg = "$zeron.chip.bg", gap = "$space.1", items = "center",
			FileIcon { name = image.name, size = 14 },
			ui.text { image.name, literal = true, truncate = true, min_w = 0, max_w = 216, text_size = "$font.size.sm" },
		}
		if not i then
			props.opacity = 0.65
			return ui.row(props)
		end
		props.label, props.cursor, props.selectable = "Open " .. image.name, "pointer", false
		props.hover = { bg = "$zeron.secondary.bg" }
		props.on_click = function() Preview.open(items, i) end
		return ui.button(props)
	end
	if not reply then
		ui.effect(function()
			if items[i].valid(desktop:peek()) then pictures.fetch(image.src) end
		end)
	end
	return ui.button {
		label = "Open " .. image.name, cursor = "pointer", p = 0, selectable = false,
		w = if inline then 76 else 148, h = if inline then 44 else 100,
		max_w = if inline then "100%" else "46%", rounded = if inline then "$radius.lg" else "$radius.xl",
		overflow = "hidden", bg = "$zeron.secondary.bg", border = 1, border_color = "$border",
		items = "center", justify = "center", hover = { border_color = "$accent" },
		on_click = function() Preview.open(items, i) end,
		if reply then replyPicture(items[i]) else ui.presence(function()
			local p = pictures.resolve(image.src)
			return if p and p.state == "ready" then p.src else "loading"
		end, function(src)
			if src == "loading" then return Icon { name = "gallery", size = 16, color = "$text.secondary" } end
			return ui.image { src = src, label = image.name, fit = if inline then "cover" else "contain",
				w_full = true, h_full = true }
		end, { w_full = true, h_full = true, items = "center", justify = "center" }),
	}
end

function M.prompt(media, text, pictures, open, link_menu, find, view)
	local byNumber, order, parts, placed = { image = {}, file = {} }, {}, {}, {}
	local gallery
	for _, item in ipairs(media.entries) do byNumber[item.marker][item.ordinal] = item end
	local function words(fragment, full)
		if #parts > 0 then fragment = string.gsub(fragment, "^ ", "") end
		fragment = string.gsub(fragment, " $", "")
		if fragment == "" then return end
		if not full then
			-- Keep earlier paragraphs above the line that contains the chip.
			local before, line = fragment:match("^(.*)\n([^\n]*)$")
			if before then
				words(before, true)
				fragment = line
				if fragment == "" then return end
			end
		end
		table.insert(parts, ui.column { w_full = full, max_w = "100%", min_w = 0,
			Markdown { text = fragment, breaks = not view, open = open, link_menu = link_menu, find = find,
				link_chip = view and view.link_chip, pictures = view and view.pictures } })
	end
	local pos = 1
	for first, kind, ordinal, after in string.gmatch(text, "()%[#(%a+) (%d+)%]()") do
		local entry = byNumber[kind] and byNumber[kind][tonumber(ordinal)]
		if entry then
			words(string.sub(text, pos, first - 1))
			if placed[entry] then
				local link = ui.text { (if kind == "file" then "File " else "Image ") .. ordinal,
					color = if entry.src then "$accent" else "$text.secondary", text_size = "$font.size.sm" }
				table.insert(parts, if entry.src then ui.button { label = "Show " .. entry.name, p = 0, bg = "#00000000",
					cursor = "pointer", on_click = function() Preview.open(gallery.items, gallery.index[entry]) end,
					link } else link)
			else
				table.insert(order, entry)
				table.insert(parts, #order)
				placed[entry] = #order
			end
			pos = after
		end
	end
	words(string.sub(text, pos))
	for _, entry in ipairs(media.entries) do
		if not placed[entry] then
			table.insert(order, entry)
			table.insert(parts, #order)
		end
	end
	gallery = galleryItems(media, order)
	for i, part in ipairs(parts) do
		if type(part) == "number" then parts[i] = tile(pictures, order[part], gallery, true) end
	end
	return ui.row { items = "center", flex_wrap = true, min_w = 0, max_w = "100%", gap = "$space.1", parts }
end

local function group(media, pictures, items, first, last)
	local function strip()
		local tiles = {}
		for i = first, last do table.insert(tiles, tile(pictures, media.entries[i], items, false)) end
		return ui.row { w_full = true, min_w = 0, flex_wrap = true, items = "center", gap = "$space.2", tiles }
	end
	if not media.entries[first].tool then return strip() end
	local open = ui.use_state(true)
	local count = last - first + 1
	local kind = media.entries[first].kind
	local label = "Viewed " .. count .. " " .. kind .. (if count == 1 then "" else "s")
	return ui.column { w_full = true, min_w = 0, gap = "$space.2",
		ui.button { label = label, self = "start", items = "center", gap = "$space.1", p = 0, h = 24,
			cursor = "pointer", expanded = open, selectable = false, bg = "#00000000", hover = { bg = "$zeron.secondary.bg" },
			on_click = function() open:set(not open:peek()) end,
			Icon { name = if kind == "file" then "document" else "gallery", size = 16, color = "$text.secondary" },
			ui.text { label, text_size = "$font.size.sm", color = "$text.secondary" },
			Icon { name = function() return if open:get() then "alt-arrow-down" else "alt-arrow-right" end,
				size = 12, color = "$text.secondary" },
		},
		ui.show(open, function()
			return ui.row { w_full = true, min_w = 0, ml = 7, gap = 12,
				ui.div { w = 1, bg = "$border", self = "stretch" },
				ui.column { grow = 1, min_w = 0, basis = 0, strip() } }
		end),
	}
end

-- Use the original gallery order for next/previous navigation, even when
-- each attachment sits inside the call that produced it.
function M.toolImage(media, pictures, index)
	return tile(pictures, media.entries[index], galleryItems(media, media.entries), true)
end

function M.gallery(media, pictures)
	local items = galleryItems(media, media.entries)
	local groups, first = {}, 1
	for i, entry in ipairs(media.entries) do
		local following = media.entries[i + 1]
		if not following or entry.tool ~= following.tool or (entry.tool and entry.kind ~= following.kind) then
			table.insert(groups, group(media, pictures, items, first, i))
			first = i + 1
		end
	end
	return ui.column { w_full = true, min_w = 0, gap = "$space.2", groups }
end

return M
