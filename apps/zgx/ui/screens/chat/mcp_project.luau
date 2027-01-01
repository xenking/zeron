local ds = require("@ds")
local M = {}

local function button(label, on_click, tone, id)
	return ds.Button { label, id = id, size = "xs", tone = tone or "ghost", on_click = on_click }
end
local function line(value)
	return ds.Text { value, style = "caption", tone = "secondary", wrap = true, w_full = true, selectable = true }
end
local function title(value)
	return ds.Text { value, style = "body", weight = "$font.weight.semibold", wrap = true, w_full = true }
end
local function stack(...)
	return ui.column { w_full = true, gap = "$space.2", ... }
end
local function row(...)
	return ui.row { w_full = true, gap = "$space.1", items = "center", flex_wrap = true, ... }
end
local function each(get, build, key)
	return ui.each(ui.computed(get), build, { key = key, gap = 8, w_full = true })
end
function M.settings(c, server)
	local cwd = c.j().working_dir
	local function current()
		if not c.active() or c.j().working_dir ~= cwd then return false end
		local ctx = c.j().skill_context or {}
		if not ctx.local_mcp or ctx.loading then return false end
		for _, item in ipairs(ctx.mcp or {}) do
			if item.name == server.name and item.revision == server.revision then return true end
		end
		return false
	end
	local confirm = ui.use_state("")
	local uri = ui.use_state("")
	local function act(action, uri)
		if not current() then return end
		c.cmd("mcp", { action = action, server = server.name, uri = uri, revision = server.revision })
	end
	local function request(action)
		return function() confirm:set(action) end
	end
	return ui.column { w_full = true, pl = 22, pr = 8, gap = 4,
		if server.enabled then stack(
			ds.TextField { value = uri, placeholder = "Exact skill URI ending in /SKILL.md", w_full = true },
			ui.show(function() return uri:get() ~= "" end,
				button("Verify URI on this server", function() act("lookup", uri:peek()) end, "secondary"))
		) else nil,
		row(button(if server.enabled then "Disable startup" else "Enable startup",
			request(if server.enabled then "disable" else "enable")),
			if server.enabled then button("Refresh", request("refresh"), "secondary") else nil),
		ui.show(function() return confirm:get() ~= "" end, function()
			return stack(line(function()
				return if confirm:get() == "refresh" then "Connect to this configured server now to read its catalog?"
					else "Change automatic startup for new sessions in this project?"
			end), row(button("Cancel", request("")),
				button("Confirm", function() act(confirm:peek()) confirm:set("") end, "secondary")))
		end),
		each(function() return server.skills end, function(item)
			return stack(title(item.name), line(item.uri), line(item.description),
				if item.dynamic then line("No verifiable manifest") else button("Verify & preview", function()
					act("preview", item.uri)
				end, "secondary"))
		end, function(entry) return entry.uri end)
	}
end

function M.preview(c)
	return ui.presence(function()
		local ctx = c.j().skill_context or {}
		return ctx.local_mcp and ctx.preview and ctx.preview.receipt or nil
	end, function(receipt)
		local preview, cwd = c.j().skill_context.preview, c.j().working_dir
		local function current()
			local ctx = c.j().skill_context or {}
			return c.active() and c.j().working_dir == cwd and ctx.local_mcp and (ctx.preview or {}).receipt == receipt
		end
		return ui.column { w_full = true, p = 8, gap = 5, rounded = "$radius.md", bg = "$zeron.secondary.bg",
			title("Verified skill · " .. preview.server), line(preview.uri),
			line("Review this external content before attaching it."),
			ui.scroll { w_full = true, max_h = 112, line(preview.text) },
			row(button("Attach SKILL.md", function()
				if current() then c.fire("attach_skill", { receipt = receipt, server = preview.server, uri = preview.uri }) end
			end, "secondary", "mcp-attach"),
			button("Discard", function()
				if current() then c.cmd("mcp", { action = "discard" }) end
			end)) }
	end)
end
return M
