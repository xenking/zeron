-- How the main window is laid out, as chosen: the sidebar collapsed away (kept across launches), and each session's panel open or not.

local route = require("@app/screens/shell/route")

local M = {}

M.rail = false
M.panel_width = nil :: State<number>?
M.panel_width_chosen = nil :: State<boolean>?

M.collapsed = ui.persist("shell_collapsed", false)
local desktop = if ui.shared("jcode", false):peek() then ui.shared("astra", {} :: any) else nil
M.panels = if desktop then ui.persist("jcode.panel_open", {} :: { [string]: boolean })
	else ui.state("shell_panel_open", {} :: { [string]: boolean })
M.expanded_panels = ui.state("shell_panel_expanded", {} :: { [string]: boolean })
local function owner(c: any): string?
	-- Persist only the open flag for this host/session, never file buffers,
	-- transcripts, task forms or arbitrary inspector selections.
	if desktop then
		local s = desktop:get()
		if not s.j or not s.j.online or not s.bookmark_key then return nil end
		if c.name == "session" and s.j.session_id == c.session then return s.bookmark_key end
		if c.name == "home" and not s.j.session_id then return s.bookmark_key end
		return nil
	end
	if c.name == "plugin" and c.plugin and c.page then
		return `page:{c.plugin}/{c.page}`
	end
	if c.name == "home" then
		return "home"
	end
	return if c.name == "session" then c.session else nil
end
local function session(): string?
	return owner(route.chat:get())
end
local split_grouped = ui.shared("split.grouped", {} :: { string })
local function sharing(id: string, peek: boolean?): { string }
	local g = if peek then split_grouped:peek() else split_grouped:get()
	if table.find(g, id) then
		return g
	end
	return { id }
end
-- Integration tools share the same resizable slot as Files. An explicit
-- file action returns to the file tabs. Closing a tool restores their state.
local inspector = if desktop then ui.shared("astra.panel", "") else nil
-- Only ordinary questions can replace the composer. Permission requests
-- need their own explicit actions even when bundled with a question.
local function inline_request(): boolean
	if not desktop or not inspector then return false end
	if inspector:get() ~= "Decision" then return false end
	local s = desktop:get()
	local j = s.j
	if s.managed or not j or not j.online or j.read_only or not j.decisions or not j.decisions[1] then return false end
	for _, request in ipairs(j.decisions) do
		if request.kind ~= "question" or request.blocked then return false end
	end
	return true
end
function M.inline_answer(): boolean
	if not inline_request() then return false end
	-- Keep Stop, Cancel and the insertion anchor available until the main
	-- editor acknowledges its clip. Dictation inside Ask keeps its own card.
	local s = desktop:get()
	return not ((s.recording or s.j.transcribing or s.j.transcript)
		and require("@app/screens/chat/voice_capture").in_prompt(s))
end
local beside = { Files = true, Git = true, Swarm = true, OpenRig = true }
function M.inspecting(): boolean
	return inspector ~= nil and beside[inspector:get()] == true
end
function M.in_chat(): string?
	if not inspector or M.inspecting() or inline_request() then return nil end
	local name = inspector:get()
	return if name ~= "" then name else nil
end
M.files = ui.computed(function(): boolean
	if M.inspecting() then return true end
	local id = session()
	if id == nil then
		return false
	end
	local open = M.panels:get()
	for _, member in sharing(id) do
		if open[member] == true then
			return true
		end
	end
	return false
end)
function M.set_files(on: boolean)
	if inspector and M.inspecting() then
		inspector:set("")
		if not on then return end
	end
	local id = owner(route.chat:peek())
	if not id then
		return
	end
	local members = sharing(id, true)
	local was_open = M.files:peek()
	local now = table.clone(M.panels:peek())
	for _, member in members do
		now[member] = if on then true else nil
	end
	M.panels:set(now)
	if not on then
		for _, member in members do
			if M.expanded_panels:peek()[member] then
				M.expanded_panels:set_key(member, nil)
			end
		end
	else
		require("@app/screens/shell/fit").panel_opened(was_open)
	end
end
function M.toggle_files()
	M.set_files(not M.files:peek())
end
M.expanded = ui.computed(function(): boolean
	local id = session()
	return id ~= nil and M.files:get() and M.expanded_panels:get()[id] == true
end)
function M.toggle_expanded()
	local id = owner(route.chat:peek())
	if not id or not M.files:peek() then
		return
	end
	M.expanded_panels:set_key(id, if M.expanded:peek() then nil else true)
end
M.sidebar_shown = ui.state("shell_sidebar_shown", 0)
M.seam_reset = ui.state("shell_seam_reset", 0)
M.palette = ui.state("shell_palette_open", false)
M.add_project = ui.state("shell_add_project_open", false)

return M
