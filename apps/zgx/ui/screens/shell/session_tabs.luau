-- The tabs on the top bar over the page (`splits` keeps them): one for each two chats or more composed together, and one for a chat alone, which navigating replac

local ds = require("@ds")
local ContextMenu = require("@ds/context_menu")
local control = require("@ds/control")
local SessionRow = require("@ds/session_row")
local motion = require("@ds/motion")
local TabStrip = require("@ds/tab_strip")
local Tooltip = require("@ds/tooltip")
local look = require("@app/screens/shell/project_look")
local route = require("@app/screens/shell/route")
local sessions = require("@account/sessions")
local splits = require("@app/screens/shell/split")

local M = {}
local jcode = ui.shared("jcode",false):peek()
local roles = if jcode then require("@app/screens/shell/roles") else nil
local routes = if jcode then require("@app/screens/chat/routes") else nil
local by_session = if jcode then ui.computed(function()
	local rows = {}
	for _, c in sessions.now:get().chats do rows[c.id] = c end
	return rows
end) else nil

local TAB_H, SLOT, LABEL_MAX, TILE = 28, 20, 160, 20
local TAB_INSET, STATUS_W = 4, 16
local LABEL_FADE = if jcode then 9 else nil
local SLIDE = { duration = 150, ease = "out(3)" }
local FADE, FADE_RATE = if jcode then 12 else 36, 12
local STACK = 3
local FAN = { { x = 0, turn = -3 }, { x = 6, turn = 3 }, { x = 10, turn = 7 } }

local tab_refs: { [string]: any } = {}
local tabs_mounted = ui.state("shell_session_tabs_mounted", 0)
local function tab_ref(id: string): any
	tabs_mounted:get()
	return tab_refs[id]
end

local function chat_of(id: string): any
    if jcode then
        local t=splits.tab(id)
        if t then
            local session = t.session or t.catalog_session
            local row = t.here and session and by_session:get()[session]
            local status = roles.tab_status(t, row and row.status)
            return {id=id,title=t.title,status=status}
        end
        return nil
    end
	for _, c in sessions.now:get().chats do
		if c.id == id then
			return c
		end
	end
	return nil
end
local function project_of(c: any): any
	if not c or not c.project then
		return nil
	end
	for _, p in sessions.projects:get() do
		if p.id == c.project then
			return p
		end
	end
	return nil
end

local recent = ui.persist("shell_session_tabs_recent", {} :: { string })

local shown = ui.computed(function(): { string }
	local out: { string } = {}
	local seen: { [string]: boolean } = {}
	for _, key in splits.tabs:get() do
		if not seen[key] then
			for _, id in splits.panes(key) do
				if chat_of(id) then
					seen[key] = true
					table.insert(out, key)
					break
				end
			end
		end
	end
	return out
end)

local function stack_of(key: string): { string }
	local peers = splits.panes(key)
    if jcode and #peers == 1 then
        return if chat_of(peers[1]) then peers else {}
    end
	local out: { string } = {}
	for _, r in recent:get() do
		if #out < STACK and table.find(peers, r) and chat_of(r) then
			table.insert(out, r)
		end
	end
	for _, peer in peers do
		if #out < STACK and not table.find(out, peer) and chat_of(peer) then
			table.insert(out, peer)
		end
	end
	return out
end

local TAB_STATES = { approval = true, input = true, working = true, waiting = true, connecting = true }
local function tab_state(key: string): string?
	local best: string? = nil
	for _, id in splits.panes(key) do
		local c = chat_of(id)
		local kind = if c then c.status else nil
		if kind and TAB_STATES[kind] and (not best or SessionRow.URGENCY[kind] < SessionRow.URGENCY[best]) then
			best = kind
		end
	end
	return best
end

local function face(key: string): string
	return stack_of(key)[1] or splits.panes(key)[1] or key
end

-- The sidebar shows a subset of a project's sessions. Keyboard navigation
-- follows the actual tab strip, including unsent drafts and cold Iroh tabs.
function M.step(by: number): boolean
	if not jcode then return false end
	local tabs = shown:peek()
	if #tabs < 2 then return false end
	local at = table.find(tabs, splits.current_key() or "")
	local i = if at then (at - 1 + by) % #tabs + 1 elseif by > 0 then 1 else #tabs
	require("@app/screens/rig").close()
	splits.focus(face(tabs[i]))
	return true
end

local function carried(payload: any): string?
	if type(payload) ~= "table" or payload.session_tab then
		return nil
	end
	return splits.dragged(payload)
end

ui.effect(function()
	local s = if jcode then chat_of(splits.focused:get()) else route.session:get()
	if not s then
		return
	end
	local was = recent:peek()
	if was[1] ~= s.id then
		local now = { s.id }
		for _, r in was do
			if r ~= s.id and #now < 64 then
				table.insert(now, r)
			end
		end
		recent:set(now)
	end
end)

local function close(key: string)
	local before = shown:peek()
	local at = table.find(before, key)
	local alone = #splits.panes(key) == 1
	local was_showing = splits.current_key() == key
	splits.close_tabs({ key })
    if jcode then return end
	if was_showing then
		local after = shown:peek()
		local next_key = if at and not alone then after[math.min(at, #after)] else nil
		if next_key then
			splits.focus(face(next_key))
		else
			route.new_chat()
		end
	end
end

function M.close_showing(): boolean
	local key = splits.current_key()
	if not key then
		return false
	end
	close(key)
	return true
end

local function close_many(list: { string }, keep: string)
	if #list == 0 then
		return
	end
	local was_showing = table.find(list, splits.current_key() or "") ~= nil
	splits.close_tabs(list)
    if jcode then return end
	if was_showing then
		splits.focus(face(keep))
	end
end

local function others(id: string, side: string?): { string }
	local list = shown:peek()
	local me = table.find(list, id) or 0
	local out: { string } = {}
	for i, other in list do
		if other ~= id and (side == nil or (side == "left" and i < me) or (side == "right" and i > me)) then
			table.insert(out, other)
		end
	end
	return out
end

local tile_enter = { opacity = { 0, 1 }, scale = { 0.6, 1 }, duration = 220, ease = "outBack(1.6)" }
local tile_exit = { opacity = 0, scale = 0.6, duration = 120, ease = "inQuad" }

local function tab_tile(id: string, place: number): Node
	return ui.presence(function(): string
		local pane = stack_of(id)[place]
		local tab = pane and splits.tab(pane)
		if not tab then return "" end
		local session = tab.session or tab.catalog_session
		local c = tab.here and session and by_session:get()[session]
		local role = roles.tab_role(tab)
		local icon = (role and role.icon) or (c and c.role_icon)
		local emoji = (c and c.role_emoji) or roles.tab_emoji(session)
		if icon and (icon ~= "bot" or not emoji) then
			return "icon:" .. icon .. ":" .. (if role then role.color else c.role_color)
		end
		if emoji then return "emoji:" .. emoji end
		local mark = routes.mark(tab.provider, tab.model) or (c and c.provider_mark)
		if mark then return "mark:" .. mark end
		return if session then "icon:chat-round-line:$text.secondary" else "icon:pen-new-square:$text.secondary"
	end, function(key: string): Node
		local kind, name, color = string.match(key, "^([^:]+):([^:]+):?(.*)$")
		if kind == "emoji" then
			return ui.text { name, literal = true, text_size = "$font.size.lg", h = TILE,
				line_height = TILE, align = "center", aria_hidden = true }
		elseif kind == "mark" then
			return ds.Mark { name = name, bare = true, size = 16 }
		elseif kind == "icon" then
			return ds.Icon { name = name, size = 16, color = color }
		end
		return ui.div {}
	end, { w = TILE, h = TILE, items = "center", justify = "center", shrink = 0, enter = tile_enter, exit = tile_exit })
end

local function pane_tile(id: string, place: number): Node
	if jcode then return tab_tile(id, place) end
	return ui.presence(function(): string
		local chat = stack_of(id)[place]
		if not chat then
			return ""
		end
		return if project_of(chat_of(chat)) then chat else `{chat}\0loose`
	end, function(which: string): Node
		local chat = string.match(which, "^[^%z]*") or ""
		if which ~= chat then
			return ds.Tile { size = TILE, inside = ds.Icon { name = "side-chat", size = 14 } }
		end
		local function now(): any
			return project_of(chat_of(chat))
		end
		return ds.Tile {
			size = TILE,
			label = function(): string?
				local p = now()
				return if p then p.name else "Chat"
			end,
			hue = function(): string?
				local p = now()
				return if p then look.of(p).hue else nil
			end,
			src = function(): string?
				local p = now()
				return if p then look.of(p).src else nil
			end,
			emoji = function(): string?
				local p = now()
				return if p then look.of(p).emoji else nil
			end,
			project = function(): string?
				local p = now()
				return if p then p.id else nil
			end,
		}
	end, { w = TILE, h = TILE, shrink = 0, enter = tile_enter, exit = tile_exit })
end

local function tile(id: string, ref: any): Node
	local function count(): number
		return #stack_of(id)
	end
	local function stacked(): boolean
		return count() >= 2
	end
	local function place(at: number): Node
		local fan = FAN[at]
		return ui.div {
			id = `session-tab-{id}-tile-{at}`,
			absolute = true,
			top = 0,
			left = fan.x,
			w = TILE,
			h = TILE,
			rounded = "$radius.sm",
			rotate = motion.tween(ui.computed(function(): number
				return if stacked() then fan.turn else 0
			end), SLIDE),
			bg = function(): string
				return if stacked() then "$zeron.menu.solid" else "#00000000"
			end,
			shadow = function(): any
				return if stacked() and at == 1 then "$shadow.sm" else false
			end,
			pane_tile(id, at),
		}
	end
	local shown_places: { any } = {
		ref = ref,
		relative = true,
		shrink = 0,
		h = TILE,
		w = motion.tween(ui.computed(function(): number
			return TILE + FAN[math.clamp(count(), 1, STACK)].x
		end), SLIDE),
	}
	for at = STACK, 2, -1 do
		table.insert(shown_places, ui.show(function(): boolean
			return count() >= at
		end, place(at)))
	end
	table.insert(shown_places, place(1))
	return ui.div(shown_places)
end

local function title(id: string): string
	if jcode then
		local tab = splits.tab(face(id))
		return if tab then roles.tab_title(tab) else ""
	end
	local c = chat_of(face(id))
	return if c then c.title else ""
end

local function still_face(key: string): Node
	local count = #stack_of(key)
	local places: { any } = { relative = true, shrink = 0, h = TILE, w = TILE + FAN[math.clamp(count, 1, STACK)].x }
	for at = math.min(count, STACK), 1, -1 do
		local fan = FAN[at]
		table.insert(places, ui.div {
			absolute = true,
			top = 0,
			left = fan.x,
			w = TILE,
			h = TILE,
			rounded = "$radius.sm",
			rotate = if count >= 2 then fan.turn else 0,
			bg = if count >= 2 then "$zeron.menu.solid" else "#00000000",
			shadow = if count >= 2 and at == 1 then "$shadow.sm" else false,
			pane_tile(key, at),
		})
	end
	return ui.row {
		grow = 1,
		min_w = 0,
		h_full = true,
		pl = ui.raw(4, "as far in as the tile is from its top"),
		pr = ui.raw(4, "the tab's inset"),
		gap = if jcode then "$zeron.space.hair" else "$zeron.space.tight",
		items = "center",
		ui.div(places),
		ds.FadeText { title(key), fade = LABEL_FADE, max_w = LABEL_MAX, min_w = 0, grow = 1, text_size = "$font.size.sm", weight = "$font.weight.medium" },
	}
end

local Tab = ui.component(function(props: { chat: string, strip: any }): Node
	local id = props.chat
	local strip = props.strip
	local hovered = ui.use_state(false)
	local held = ui.use_state(false)
	local own = ui.ref()
	local leading = if jcode then ui.ref() else nil
	local caption = if jcode then ui.ref() else nil
	tab_refs[id] = own
	ui.on_cleanup(function()
		if tab_refs[id] == own then
			tab_refs[id] = nil
		end
	end)
	local function active(): boolean
		if jcode and require("@app/screens/rig").active() then return false end
		local s = if jcode then chat_of(splits.focused:get()) else route.session:get()
		return s ~= nil and splits.current_key() == id
	end
	local function close_button(): Node
		return ds.IconButton {
			label = "Close tab", tooltip = false, size = "sm", tone = "quiet",
			w = SLOT, h = SLOT, rounded = "$radius.sm",
			on_click = function() close(id) end,
			ds.Icon { name = "close", size = 12 },
		}
	end
	return ContextMenu {
		label = ui.t("panel.tab.actions"),
		ring = "$radius.lg",
		shrink = 0,
		items = function(): { any }
            local items = {
				{ label = ui.t("panel.tab.close"):get(), icon = "close-thin", on_select = function()
					close(id)
				end },
				{ label = ui.t("panel.tab.close_others"):get(), on_select = function()
					close_many(others(id), id)
				end },
				{ label = ui.t("panel.tab.close_left"):get(), on_select = function()
					close_many(others(id, "left"), id)
				end },
				{ label = ui.t("panel.tab.close_right"):get(), on_select = function()
					close_many(others(id, "right"), id)
				end },
            }
            if jcode and splits.focused:peek() and not active() then
                table.insert(items,1,{label="Open to the left",on_select=function()
                    splits.drop(face(id),splits.focused:peek(),"left",false)
                end})
            end
            return items
		end,
		ui.row {
			id = if jcode and splits.tab(id) then "jcode-tab-"..tostring(splits.tab(id).id) else `session-tab-{id}`,
			ref = own,
			on_mount = function()
				tabs_mounted:set(tabs_mounted:peek() + 1)
			end,
			role = "tab",
			tooltip = if jcode then Tooltip.of(function() return title(id) end) else nil,
			label = function(): string
				return title(id)
			end,
			selected = active,
			h = TAB_H,
			shrink = 0,
			-- The button borrows caption space. Measure the current unshrunk
			-- text so a rename or a new question under the pointer still
			-- occupies exactly the width the tab would have at rest.
			w = if jcode then function(): any
				if not hovered:get() then return "auto" end
				local gap = (ui.theme.get("zeron.space.hair") :: number?) or 2
				local label = math.min(LABEL_MAX, caption.width or 0)
				local status = if tab_state(id) then gap + STATUS_W else 0
				return ui.raw(TAB_INSET * 2 + (leading.width or TILE) + gap + label + status, "tab without close button")
			end else nil,
			min_w = if jcode then function(): number
				return ui.raw(if tab_state(id) then 88 else 70, "room for one glyph beside the close button")
			end else nil,
			pl = ui.raw(TAB_INSET, "as far in as the tile is from its top"),
			pr = ui.raw(TAB_INSET, "the tab's inset"),
			gap = if jcode then "$zeron.space.hair" else "$zeron.space.tight",
			items = "center",
			rounded = "$radius.lg",
			cursor = "pointer",
			relative = true,
			active = { bg = "$pressed" },
			color = function(): string
				return if active() or hovered:get() then "$text.primary" else "$text.secondary"
			end,
			on_hover = function(inside: boolean)
				hovered:set(inside)
			end,
			on_click = function()
				if jcode then require("@app/screens/rig").close() end
				splits.focus(face(id))
			end,
			on_aux_click = function(e: any)
				if e.button == "middle" then
					close(id)
				else
					route.aux_click(e)
				end
			end,
			focus = control.ring,
			on_key = TabStrip.keys(id, function(): { string }
				return shown:peek()
			end, function(other: string)
				route.keep_keys()
				splits.focus(face(other))
			end, function(other: string): any
				return tab_refs[other]
			end),
			on_press = function(e: any)
				strip.press(e)
			end,
			on_drag = function(): any
				strip.begin(id)
				return { session_tab = id, session = face(id) }
			end,
			on_drag_end = function(payload: any, accepted: boolean)
				splits.dragging:set(false)
				strip.ended(payload, accepted)
			end,
			drag_preview = function(): Node
				return strip.preview(id)
			end,
			opacity = function(): number
				return strip.opacity(id)
			end,
			drop_when = function(payload: any): boolean
				return carried(payload) ~= nil
			end,
			on_drag_over = function(payload: any)
				local chat = carried(payload)
				if not chat then
					return
				end
				local can = splits.can_join(chat, id)
				if held:peek() ~= can then
					held:set(can)
				end
			end,
			on_drag_leave = function()
				held:set(false)
			end,
			on_drop = function(payload: any)
				held:set(false)
				local chat = carried(payload)
				if not chat then
					return
				end
				splits.join_tab(chat, id)
			end,
			on_drag_spring = function(payload: any): boolean
				local chat = carried(payload)
				if not chat or payload.split_pane or not held:peek() or active() then
					return false
				end
				splits.focus(face(id))
				return true
			end,
			TabStrip.Wash(function(): boolean
				return (hovered:get() or held:get()) and not active()
			end),
			tile(id, leading),
			ds.FadeText {
				function(): string
					return title(id)
				end,
				scroll_hover = if jcode then hovered else nil,
				text_ref = caption,
				fade = LABEL_FADE,
				fade_start = if jcode then 0 else nil,
				shrink = if jcode then 1 else nil,
				max_w = LABEL_MAX,
				min_w = 0,
				text_size = "$font.size.sm",
				weight = "$font.weight.medium",
			},
			ui.show(function() return not jcode or tab_state(id) ~= nil end, function()
				return ui.row {
					w = if jcode then STATUS_W else SLOT,
					h = SLOT,
					shrink = 0,
					items = "center",
					justify = "center",
					ui.presence(function(): string
						return if not jcode and hovered:get() then "close" else tab_state(id) or ""
					end, function(which: string): Node
						if which == "" then
							return ui.div {}
						end
						if which ~= "close" then
							return ui.div { id = `session-tab-{id}-state`, SessionRow.state(which :: any) }
						end
						return close_button()
					end, { shrink = 0 }),
				}
			end),
			if jcode then ui.show(function() return hovered:get() end, function()
				return ui.row { shrink = 0, close_button() }
			end) else nil,
		},
	}
end)

local function read_num(v: any): number
	if type(v) == "function" then
		local n = v()
		return if type(n) == "number" then n else 0
	end
	return if type(v) == "number" then v else 0
end

function M.Strip(props: { window_x: (() -> number)?, width: (() -> number)?, start: (() -> number)?, right: (() -> number)?, left: (() -> number)? }): Node
	local p = props or {} :: any
	local offset = ui.state("shell_session_tabs_offset", 0)
	local view = if p.width == nil then ui.ref() else nil
	local content = ui.ref()
	local start_source = p.start or p.left
	local start_at = ui.computed(function(): number
		return read_num(start_source)
	end)
	local rest_room = ui.computed(function(): number
		if p.width ~= nil then
			return math.max(0, read_num(p.width) - start_at:get() - read_num(p.right))
		end
		return math.max(0, (view and view.width) or 0)
	end)
	local strip = TabStrip.new {
		key = "session_tab",
		items = function(): { string }
			return shown:get()
		end,
		width = function(id: string): number
			local r = tab_ref(id)
			return if r then r.width or 0 else 0
		end,
		content = content,
		offset = offset,
		selected = function(): string?
			if jcode and require("@app/screens/rig").active() then return nil end
			return if jcode or route.session:get() then splits.current_key() else nil
		end,
		face = still_face,
		commit = function(id: string, index: number)
			local onto = shown:peek()[index]
			if onto and onto ~= id then
				splits.move_tab(id, onto)
			end
		end,
		on_away = function(away: boolean)
			splits.dragging:set(away)
		end,
		h = TAB_H,
		rounded = "$radius.lg",
	}
	local function bands(): { number }
		local at = offset:get() or 0
		local room = rest_room:get() or 0
		local past = (content.width or 0) - room - at
		return { math.clamp(at * FADE_RATE, 0, FADE), math.clamp(past * FADE_RATE, 0, FADE) }
	end
	ui.effect(function()
		local s = if jcode then chat_of(splits.focused:get()) else route.session:get()
		local list = shown:get()
		local total = content.width or 0
		local room = rest_room:get() or 0
		strip.order:get()
		if not s or room <= 0 then
			return
		end
		if strip.busy() then
			return
		end
		for _, id in list do
			local r = tab_ref(id)
			if not r or (r.width or 0) <= 0 then
				return
			end
		end
		local left = 0
		local gap = (ui.theme.get("zeron.space.hair") :: number?) or 2
		for _, id in list do
			local r = tab_refs[id]
			local w = if r then r.width or 0 else 0
			if splits.current_key() == id then
				local right = left + w
				local at = offset:peek() or 0
				local want = at
				if w + 2 * FADE >= room then
					want = left - (room - w) / 2
				elseif left - FADE < at then
					want = left - FADE
				elseif right + FADE > at + room then
					want = right + FADE - room
				end
				want = math.clamp(want, 0, math.max(0, total - room))
				if math.abs(want - at) > 0.5 then
					offset:set(want)
				end
				return
			end
			left += w + gap
		end
	end)
	local start = motion.tween(start_at, motion.sidebar)
	return ui.row {
		absolute = true,
		left = function(): number
			return -read_num(p.window_x)
		end,
		right = 0,
		top = function(): number
			return ui.raw(ds.TitleBar.middle() - 17, "on the top bar's line")
		end,
		h = 34,
		pointer_events = "none",
		ui.row(strip.zone {
			id = "session-tabs",
			role = "tablist",
			label = "Open chats",
			relative = true,
			grow = 1,
			min_w = 0,
			h_full = true,
			ml = start,
			items = "center",
			window_drag = true,
			pointer_events = "auto",
			pr = function(): any
				return ui.raw(read_num(p.right), "clear of the title bar's controls at the right")
			end,
			strip.Frame(ui.scroll_x {
				id = "session-tabs-scroll",
				ref = view,
				offset = offset,
				grow = 1,
				min_w = 0,
				h = TAB_H,
				fade_x = bands,
				ui.row {
					ref = content,
					relative = true,
					gap = "$zeron.space.hair",
					items = "center",
					strip.Highlight(),
					ui.each(strip.order, function(id: string): Node
						return Tab { chat = id, strip = strip }
					end, {
						key = function(id: string): string
							return id
						end,
						direction = "row",
						gap = "$zeron.space.hair",
						animate = motion.tab_slide(),
					}),
					if jcode then require("@app/screens/rig").tab() else nil,
				},
			}),
		}),
	}
end

return M
