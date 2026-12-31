-- A chat's links' context menus where they aren't the web's (ds/markdown's `link_menu`; ds/links makes the entries): a chat mentioned   Open, Copy link (its Zeron

local ds = require("@ds")
local Links = require("@ds/links")
local FileLinks = require("@app/screens/chat/file_links")
local sessions = require("@account/sessions")
local files = require("@app/screens/files/api")

local function base_name(path: string): string
	return string.match(path, "([^/]+)/?$") or path
end

return function(open: (target: string) -> (), session: () -> any?): (target: string) -> { Links.Entry }?
	return function(target: string): { Links.Entry }?
		local chat = string.match(target, "^zeron%-chat:([%w%-_]+)$")
		if chat then
			return Links.chat {
				open = function()
					open(target)
				end,
				copy = function()
					sessions.link(chat):after(function(link: any)
						if type(link) == "string" then
							Links.copy(link)
						end
					end, function()
						ds.toast.show { title = ui.t("ds.links.link_not_ready"), tone = "danger" }
					end)
				end,
			}
		end
		if Links.web(target) then
			return nil
		end
		local s = session()
		local cwd = if s then s.cwd else nil
		local r = FileLinks.resolve(target, cwd)
		if not r then
			return {}
		end
		local path = r.path
		local document = FileLinks.document(s, r)
		if document then
			local items = Links.file {
				open = function() document("open") end,
				path = if cwd and not r.outside then `{(string.gsub(cwd, "/+$", ""))}/{path}` else path,
			}
			table.insert(items, 2, { label = "Show in Finder", icon = "folder", on_select = function() document("reveal") end })
			return items
		end
		if r.outside then
			return Links.file { path = path }
		end
		local here = s ~= nil and (s.device == nil or s.device == sessions.now:peek().here)
		local device = if s then s.device else nil
		local attached = if ui.shared("jcode", false):peek() then ui.shared("astra", {} :: any) else nil
		if attached then
			local state = attached:peek()
			local w = state.workspace
			if not s or not w or not w.can_browse or not state.j.online or state.managed
				or w.session ~= s.id or state.j.session_id ~= s.id or w.cwd ~= cwd then
				return Links.file { path = path }
			end
			-- A Jcode attachment has its own token, even if two hosts report
			-- the same absolute path and the same session identifier.
			device = state.token
			here = w.local_owner == true
		end
		return Links.file {
			open = function()
				if attached and attached:peek().token ~= device then return end
				open(target)
			end,
			reveal = if here and s and cwd
				then function()
					if attached and attached:peek().token ~= device then return end
					files.reveal({ chat = s.id, device = device, root = cwd }, path):after(function() end, function()
						ds.toast.show { title = ui.t("files.workspace.not_revealed", { name = base_name(path), platform = ds.Locale.platform() }), tone = "danger" }
					end)
				end
				else nil,
			path = if cwd then `{(string.gsub(cwd, "/+$", ""))}/{path}` else path,
		}
	end
end
