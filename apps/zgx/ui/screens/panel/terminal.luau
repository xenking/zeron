-- A terminal tab: a shell on the session's device, in its folder, through the engine's terminal calls (src/terminal.rs), drawn by zgx's terminal.

local ds = require("@ds")
local state = require("@app/screens/panel/state")
local api = require("@app/screens/panel/terminal_api")
local files_paths = require("@app/screens/files/paths")

type Tab = state.Tab

local M = {}
local jcode = ui.shared("jcode", false)
local host = ui.shared("astra", {} :: any)

local function owner(token: string): boolean
	local s = host:peek()
	return s.token == token and s.j.online and not s.managed and s.workspace.local_owner
		and s.workspace.session == s.j.session_id and s.workspace.session ~= ""
end

local function send(token: string, action: string, value: string?)
	if owner(token) then
		ui.invoke("astra", { op = "workspace", token = token, arg = { action = action, value = value or "" } })
	end
end

local target_of = files_paths.target_of

local function session_of(tab_id: string): any?
	local ok, t = pcall(api.term, tab_id)
	return if ok then t else nil
end

function M.title(tab: Tab): string?
	local t = session_of(tab.id)
	if not t then
		return nil
	end
	local ok, title = pcall(function()
		return t.title
	end)
	return if ok and type(title) == "string" and title ~= "" then title else nil
end

function M.closing(tab: Tab, done: (boolean) -> ())
	if jcode:peek() then
		local s = host:peek()
		done(tab.device == s.token and s.workspace.terminal_open)
		return
	end
	if not tab.terminal then
		done(false)
		return
	end
	api.status(tab.terminal, tab.device):after(function(s: any)
		done(s ~= nil and s.busy == true)
	end, function()
		done(true)
	end)
end

function M.close(tab: Tab)
	if jcode:peek() then
		if tab.device then send(tab.device, "close_terminal") end
		return
	end
	local t = session_of(tab.id)
	if t then
		pcall(function()
			t:close()
		end)
	end
	if tab.terminal then
		api.close(tab.terminal, tab.device):after(function() end, function() end)
	end
end

export type Props = { key: string, tab: string, project: any?, session: any?, [any]: any }

-- The Zeron tab still owns focus, closing and confirmation. Jcode provides
-- PTY output and accepts explicit lines, never a device-supplied shell command.
local function workspace_terminal(props: Props): Node
	local token = host:peek().token
	local command = ui.use_state("")
	local input = ui.ref()
	ui.on_cleanup(state.focuser(props.key, props.tab, function()
		local field = input:peek()
		if field and owner(token) then field:focus() end
	end))
	local function screen(): string
		local s = host:get()
		if not owner(token) or props.key ~= `jcode:{token}:{s.workspace.session}` then return "denied" end
		if s.workspace.terminal_open then return "running" end
		return "stopped"
	end
	ui.effect(function()
		local mode = screen()
		local tab = state.find(props.key, props.tab)
		if mode == "running" and tab and tab.device ~= token then
			state.set_terminal(props.key, props.tab, token, token, nil)
		end
	end)
	return ui.column {
		id = `panel-terminal-{props.tab}`, w_full = true, grow = 1, min_h = 0, px = "$space.2", pt = "$space.2",
		ui.show(function() return host:get().workspace.error ~= "" end,
			ds.Text { function() return host:get().workspace.error end, tone = "danger", style = "caption", wrap = true }),
		ui.presence(screen, function(mode: string): Node
			if mode == "denied" then
				return ds.EmptyState {
					icon = "terminal", size = "sm", fill = true,
					title = ui.t("panel.terminal.no_session") :: any,
					body = "A terminal requires a verified local owner on this host.",
				}
			elseif mode == "stopped" then
				return ds.EmptyState {
					icon = "terminal", size = "sm", fill = true, title = ui.t("panel.terminal.label") :: any,
					body = host:peek().workspace.cwd,
					action = { label = "Start terminal", on_click = function() send(token, "terminal") end },
				}
			end
			return ui.column {
				w_full = true, grow = 1, min_h = 0, gap = "$space.2", pb = "$space.2",
				ui.scroll {
					w_full = true, grow = 1, min_h = 0,
					ds.Text { function() return host:get().workspace.terminal end, style = "mono", wrap = true, w_full = true },
				},
				ui.row {
					w_full = true, items = "center", gap = "$space.1",
					ds.TextField {
						input_ref = input, input_id = "panel-terminal-input", value = command,
						placeholder = "Shell command", grow = 1, min_w = 0, size = "sm",
						on_commit = function(line: string)
							if screen() == "running" then
								send(token, "input", line)
								command:set("")
							end
						end,
					},
					ds.Button { "Interrupt", size = "xs", tone = "ghost", on_click = function() send(token, "interrupt") end },
				},
			}
		end, { w_full = true, grow = 1, min_h = 0 }),
	}
end

M.Terminal = ui.component(function(props: Props): Node
	if jcode:peek() then return workspace_terminal(props) end
	local key, id = props.key, props.tab
	local function tab(): Tab?
		state.of(key)
		return state.find(key, id)
	end
	local failed = ui.use_state(nil :: { key: string?, text: string? }?)
	local t0 = tab()
	ui.after(0, function()
	if t0 and not t0.command then
		local target = target_of(props.project, props.session)
		if not target and (string.sub(key, 1, 5) == "page:" or key == state.NO_PROJECT) then
			target = { chat = key }
		end
		if not target then
			failed:set({ key = "panel.terminal.no_session" })
		else
			local function fail(err: any)
				local m = if type(err) == "table" and err.message then tostring(err.message) else tostring(err)
				if m == "offline" then
					failed:set({ key = "panel.terminal.offline" })
				elseif string.find(string.lower(m), "unknown method", 1, true) then
					failed:set({ key = "panel.terminal.update" })
				else
					failed:set({ text = m })
				end
			end
			local known = t0.terminal
			local run = t0.run
			if not known and run then
				local home_api = require("@app/screens/panel/home_api")
				home_api.run_action(run.space, run.chat, run.device, run.action):after(function(terminal: string)
					if not state.find(key, id) then
						api.close(terminal, run.device):after(function() end, function() end)
						return
					end
					state.set_terminal(key, id, terminal, run.device, nil)
					api.command(terminal, run.device):after(function(command: string)
						if state.find(key, id) then
							state.set_terminal(key, id, terminal, run.device, command)
						end
					end, fail)
				end, fail)
			elseif known then
				api.command(known, target.device):after(function(command: string)
					state.set_terminal(key, id, known, target.device, command)
				end, fail)
			else
				api.start(target):after(function(r: any)
					state.set_terminal(key, id, nil, target.device, r.command, r.claim)
					api.claimed(r.claim):after(function(terminal: string)
						local now = state.find(key, id)
						if now then
							state.set_terminal(key, id, terminal, now.device, now.command)
							api.command(terminal, target.device):after(function(command: string)
								local still = state.find(key, id)
								if still then
									state.set_terminal(key, id, terminal, still.device, command)
								end
							end, function() end)
						else
							api.close(terminal, target.device):after(function() end, function() end)
						end
					end, function() end)
				end, fail)
			end
		end
	end
	end)
	local function kind(): string
		if failed:get() then
			return "failed"
		end
		local t = tab()
		return if t and t.command then "ready" else "opening"
	end
	return ui.column {
		id = `panel-terminal-{id}`,
		w_full = true,
		grow = 1,
		min_h = 0,
		ui.presence(kind, function(which: string): Node
			if which == "failed" then
				local why = failed:peek()
				return ds.EmptyState {
					icon = "terminal",
					size = "sm",
					fill = true,
					title = ui.t("panel.terminal.failed") :: any,
					body = (if why and why.key then ui.t(why.key) else (if why then why.text else nil) or "") :: any,
				}
			elseif which == "opening" then
				return ui.column { w_full = true, grow = 1 }
			end
			local t = tab() :: Tab
			local term = api.term(id, {
				command = t.command,
				cwd = "~",
			})
			ui.on_cleanup(state.focuser(props.key, id, function()
				if term and term.focus then
					term:focus()
				end
			end))
			return ui.column {
				w_full = true,
				grow = 1,
				min_h = 0,
				px = "$space.2",
				pt = "$space.2",
				api.view {
					term = term,
					label = ui.t("panel.terminal.label"),
					relative = true,
					w_full = true,
					grow = 1,
					min_h = 0,
				},
			}
		end, { w_full = true, grow = 1, min_h = 0 }),
	}
end)

return M
