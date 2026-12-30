-- Only row-bound opaque handles can produce a picture. A typed marker merely
-- chooses where in this prompt to draw an image already supplied by Jcode.
local Icon = require("@ds/icon")
local Markdown = require("@ds/markdown")
local Preview = require("@app/screens/chat/media_preview")
local desktop = ui.shared("astra", {})
local M = {}

function M.project(row, token, session)
	local images, files, key = {}, {}, { token, session, row.id }
	for _, image in ipairs(row.images) do
		if image.video then
			table.insert(files, { kind = "file", name = image.name })
		else
			table.insert(images, image)
			table.insert(key, (if image.tool then "t" else "i") .. image.src .. "/" .. image.ordinal)
		end
	end
	local media = if #images > 0 then {
		key = table.concat(key, "."), token = token, session = session, images = images,
	} else nil
	return media, if #files > 0 then files else nil
end

local function galleryItems(media, images)
	local function valid(s)
		return s.token == media.token and not s.managed and s.j and s.j.online and s.j.session_id == media.session
	end
	local items = {}
	for i, image in ipairs(images) do
		items[i] = { kind = "image", name = image.name, token = media.token, valid = valid,
			read = function(thumb)
				return ui.call("astra.history_image", {
					token = media.token, session = media.session, src = image.src, thumb = thumb,
				})
			end }
	end
	return items
end

local function tile(pictures, images, items, i, inline)
	local image = images[i]
	ui.effect(function()
		if items[i].valid(desktop:peek()) then pictures.fetch(image.src) end
	end)
	return ui.button {
		label = "Open " .. image.name, cursor = "pointer", p = 0, selectable = false,
		w = if inline then 76 else 148, h = if inline then 44 else 100,
		max_w = if inline then "100%" else "46%", rounded = if inline then "$radius.lg" else "$radius.xl",
		overflow = "hidden", bg = "$zeron.secondary.bg", border = 1, border_color = "$border",
		items = "center", justify = "center", hover = { border_color = "$accent" },
		on_click = function() Preview.open(items, i) end,
		ui.presence(function()
			local p = pictures.resolve(image.src)
			return if p and p.state == "ready" then p.src else "loading"
		end, function(src)
			if src == "loading" then return Icon { name = "gallery", size = 16, color = "$text.secondary" } end
			return ui.image { src = src, label = image.name, fit = if inline then "cover" else "contain",
				w_full = true, h_full = true }
		end, { w_full = true, h_full = true, items = "center", justify = "center" }),
	}
end

function M.prompt(media, text, pictures, open, link_menu, find)
	local byNumber, order, parts, placed = {}, {}, {}, {}
	local items
	for _, image in ipairs(media.images) do byNumber[image.ordinal] = image end
	local function words(fragment)
		if #parts > 0 then fragment = string.gsub(fragment, "^ ", "") end
		fragment = string.gsub(fragment, " $", "")
		if fragment == "" then return end
		table.insert(parts, ui.column { max_w = "100%", min_w = 0,
			Markdown { text = fragment, breaks = true, open = open, link_menu = link_menu, find = find } })
	end
	local pos = 1
	for first, ordinal, after in string.gmatch(text, "()%[#image (%d+)%]()") do
		local n = tonumber(ordinal)
		local image = byNumber[n]
		if image then
			words(string.sub(text, pos, first - 1))
			local index = placed[n]
			if index then
				table.insert(parts, ui.button { label = "Show " .. image.name, p = 0, bg = "#00000000",
					cursor = "pointer", on_click = function() Preview.open(items, index) end,
					ui.text { "Image " .. n, color = "$accent", text_size = "$font.size.sm" } })
			else
				table.insert(order, image)
				table.insert(parts, #order)
				placed[n] = #order
			end
			pos = after
		end
	end
	words(string.sub(text, pos))
	for _, image in ipairs(media.images) do
		if not placed[image.ordinal] then
			table.insert(order, image)
			table.insert(parts, #order)
		end
	end
	items = galleryItems(media, order)
	for i, part in ipairs(parts) do
		if type(part) == "number" then parts[i] = tile(pictures, order, items, part, true) end
	end
	return ui.row { items = "center", flex_wrap = true, min_w = 0, max_w = "100%", gap = "$space.1", parts }
end

local function group(media, pictures, items, first, last)
	local function strip()
		local tiles = {}
		for i = first, last do table.insert(tiles, tile(pictures, media.images, items, i, false)) end
		return ui.row { w_full = true, min_w = 0, flex_wrap = true, gap = "$space.2", tiles }
	end
	if not media.images[first].tool then return strip() end
	local open = ui.use_state(true)
	local count = last - first + 1
	local label = "Viewed " .. count .. (if count == 1 then " image" else " images")
	return ui.column { w_full = true, min_w = 0, gap = "$space.2",
		ui.button { label = label, self = "start", items = "center", gap = "$space.1", p = 0, h = 24,
			cursor = "pointer", expanded = open, selectable = false, bg = "#00000000", hover = { bg = "$zeron.secondary.bg" },
			on_click = function() open:set(not open:peek()) end,
			Icon { name = "gallery", size = 16, color = "$text.secondary" },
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

function M.gallery(media, pictures)
	local items = galleryItems(media, media.images)
	local groups, first = {}, 1
	for i, image in ipairs(media.images) do
		local following = media.images[i + 1]
		if not following or image.tool ~= following.tool then
			table.insert(groups, group(media, pictures, items, first, i))
			first = i + 1
		end
	end
	return ui.column { w_full = true, min_w = 0, gap = "$space.2", groups }
end

return M
