-- Delivery policy is a local preference. Never store a destructive send intent
-- in a draft, and never treat the position of a row as its identity.
local ds = require("@ds")
local Resize = require("@ds/resize_edge")
local Dropdown = require("@ds/dropdown")
local prefs = require("@app/screens/settings/prefs")
local M = {}
local choices = {
	queue = { label = "Queue", icon = "send-queue", hint = "Send when the agent finishes" },
	steer = { label = "Steer", icon = "send-steer", hint = "Guide the next step without stopping work in progress" },
	interrupt = { label = "Interrupt", icon = "send-interrupt", hint = "Stop the current turn and send now" },
}
local function has(j, cap)
	return table.find(j.capabilities or {}, cap) ~= nil
end

local function selected()
	local mode = prefs.delivery:get()
	return if choices[mode] then mode else "queue"
end

function M.mode(j)
	if not j.running then return "send" end
	local mode = selected()
	if mode == "queue" and not has(j, "queued_prompt_fifo_v1") then return "after_yield" end
	return mode
end

function M.label()
	return choices[selected()].label
end
function M.icon()
	return choices[selected()].icon
end

function M.picker(c)
	return ui.show(function() return c.j().running and c.has("queued_prompts") end, function()
		return Dropdown {
			label = "Send during a turn", value = prefs.delivery, placement = c.place, search = false,
			width = 280,
			items = function()
				local items = {}
				for _, name in ipairs({"steer", "queue", "interrupt"}) do
					local opt = choices[name]
					table.insert(items, {value=name, label=opt.label, icon=opt.icon, description=opt.hint,
						disabled=name=="interrupt" and not c.has("queued_prompt_batch_interrupt_v1")})
				end
				return items
			end,
			trigger = function(menu)
				return ds.Button {
					id = "composer-delivery", size = "xs", tone = "ghost", px = "$space.1", gap = "$space.1",
					label = function() return "Default during a turn · " .. M.label() end,
					tooltip = function() return choices[selected()].hint .. " · Change default" end,
					on_click = menu.toggle,
					ds.Icon { name = M.icon, size = 14,
						color = function() return if selected()=="interrupt" then "$warning" else "$text.secondary" end },
					ui.show(function() return c.width() >= 455 end, ui.text {M.label, text_size="$font.size.xs"}),
					ds.Icon { name = "alt-arrow-down", size = 10 },
				}
			end,
			on_choose = function(v)
				if c.active() and choices[v] then prefs.delivery:set(v) end
			end,
		}
	end)
end

local function lane(item)
	return if item.mode=="steer" then "steer" else "queue"
end
local function eligible(j)
	local ids = {}
	for _, item in ipairs(j.queue or {}) do
		if not item.editing then table.insert(ids,item.id) end
	end
	return ids
end

-- Dragging never changes delivery or the relative slots of the other lane.
local function reorder(j, group, from, to, cmd)
	local ids, positions = {}, {}
	for i, item in ipairs(j.queue) do
		ids[i] = item.id
		if lane(item)==group then table.insert(positions,i) end
	end
	if from==to or not positions[from] or not positions[to] then return end
	local direction = if to>from then 1 else -1
	local dragged = ids[positions[from]]
	for n=from,to-direction,direction do ids[positions[n]]=ids[positions[n+direction]] end
	ids[positions[to]]=dragged
	cmd("reorder", {ids=ids})
end

local function action(icon, title, tip, click, narrow, disabled)
	return ds.Button {
		size="xs", h=24, min_w=24, px="$space.1", gap="$space.1", tone="ghost",
		label=title, tooltip=tip, on_click=click, disabled=disabled,
		ds.Icon {name=icon,size=14},
		if narrow then ui.show(function() return not narrow() end,ui.text {title,text_size="$font.size.xs"}) else nil,
	}
end

function M.strip(c)
	local folded = ui.use_state(false)
	local size = ui.use_state(0)
	local ref = ui.ref()
	local function narrow() return (ref.width or 0)<464 end
	local function j() return c.state:get().j or {} end
	local function items() return j().queue or {} end
	local function groupRows(group)
		local rows={}
		for _,item in ipairs(items()) do
			if lane(item)==group then table.insert(rows,item) end
		end
		return rows
	end
	local function mixed()
		return #groupRows("queue")>0 and #groupRows("steer")>0
	end
	local function canBatch()
		return has(j(),"queued_prompt_batch_interrupt_v1") and #eligible(j())>1
	end
	local reviewing = ui.shared("astra.panel","")
	local function header() return #items()>1 end
	ui.effect(function()
		if reviewing:get()=="Queue" then folded:set(false) end
	end)
	local function row(item)
		local owner = c.state:peek().token
		local id = item.id
		local mode = lane(item)
		local nextMode = if mode=="queue" then "steer" else "queue"
		local change = choices[nextMode]
		local function current()
			if c.state:peek().token~=owner or not c.allowed() then return nil end
			for _,r in ipairs(c.state:peek().j.queue or {}) do
				if r.id==id and r.mode==item.mode and r.editing==item.editing then return r end
			end
			return nil
		end
		local function deliver()
			if not current() or j().rollout then return end
			if nextMode=="steer" and not j().running then return end
			local wire = if nextMode=="queue" and not has(j(),"queued_prompt_fifo_v1") then "after_yield" else nextMode
			c.cmd("mode",{id=id,mode=wire})
		end
		local text = string.gsub(item.text,"%s+"," ")
		local count = item.attachments or 0
		return ui.row {
			w_full=true, h=30, items="center", gap="$space.1", role="listitem", label=item.text,
			ui.div {w=20, h=22, items="center", justify="center", shrink=0, cursor="grab",
				tooltip=if item.editing then "On hold" else choices[mode].label .. " · " .. choices[mode].hint,
				ds.Icon {name=if item.editing then "clock-circle" else choices[mode].icon,
					size=14, color=if mode=="steer" then "$accent.text" else "$text.tertiary"} },
			if count>0 then ui.text {"+"..tostring(count), text_size="$font.size.xs", color="$text.secondary",tooltip="Attachments"} else nil,
			ui.div {grow=1, min_w=0, basis=0,
				ui.text {if text=="" then item.skill or "Attachment" else text, literal=true, w_full=true,
					truncate=true,text_size="$font.size.sm",tooltip=item.text}},
			if item.editing then action("action-play","Resume","Release this hold",function()
				if current() then c.cmd("hold",{id=id,editing=false}) end
			end,narrow)
			else ui.show(function()return j().running==true end,function()
				return action(change.icon,change.label,change.hint,deliver,narrow,function()return j().rollout~=nil end)
			end),
			if not item.editing then ui.show(function() return j().running==true end, function()
				return action(choices.interrupt.icon,"Interrupt",choices.interrupt.hint,function()
					if current() and j().running then c.interrupt(id) end
				end,narrow)
			end, action("arrow-up","Send","Send this message now",function()
				if current() and not j().running then c.interrupt(id) end
			end,narrow)) else nil,
			ui.show(function() return reviewing:get()=="Queue" and not item.editing and has(j(),"queued_prompt_editing") end,function()
				return action("clock-circle","Hold","Pause delivery",function()
					if current() then c.cmd("hold",{id=id,editing=true}) end
				end)
			end),
			action("pen","Edit","Edit message",function()
				local r=current()
				if r then
					if reviewing:peek()=="Queue" then reviewing:set("") end
					c.edit(r)
				end
			end),
			action("trash-bin-minimalistic","Remove","Remove message",function()
				if current() then c.cmd("remove",{id=id}) end
			end),
		}
	end
	local function group(name)
		local list = ui.computed(function()return groupRows(name)end)
		return ui.show(function()return #list:get()>0 end,function()
			local owner = c.state:peek().token
			return ui.column { w_full=true,role="list",label=choices[name].label,
				ui.show(mixed,ui.text {function()return choices[name].label.." · "..#list:get() end,
					text_size="$font.size.xs", color="$text.secondary"}),
				ui.each(list,row,{key=function(item)
					return ui.json.encode({owner,item.id,item.text,item.mode,item.editing,item.attachments})
				end,reorder=function(from,to)
					if c.state:peek().token==owner and c.allowed() then reorder(j(),name,from,to,c.cmd) end
				end,item_label=function(item)return item.text end}),
			}
		end)
	end
	local function batch()
		return ui.presence(function()
			return if canBatch() then ui.json.encode({c.state:get().token,eligible(j()),j().running}) else nil
		end,function(key)
			local running = j().running
			return action("git-merge",if running then "Interrupt & send all" else "Send together",
				if running then "Stop this turn and send all unheld messages as one batch" else "Send all unheld messages as one batch",
				function()
					if not c.allowed() or j().rollout or not canBatch() then return end
					local ids = eligible(j())
					if key==ui.json.encode({c.state:get().token,ids,j().running}) then c.cmd("interrupt_batch",{ids=ids}) end
				end,function()return (ref.width or 0)<330 end,function()return j().rollout~=nil end)
		end)
	end
	return ui.presence(function()
		return if c.visible() and #items()>0 then c.state:get().token else nil
	end,function()
		folded:set(false)
		local inner = ui.ref()
		local function expanded() return not header() or not folded:get() end
		local function content() return inner.height or #items()*30 end
		local resize = Resize.new {
			id="delivery-resize", label="Resize queued messages", min=84, value=size,
			initial=function()return 138 end, max=function()return Resize.maxHeight(126)end,
			content=content, enabled=expanded,
		}
		return ui.column {id="delivery-strip",w_full=true,px="$space.3",pt="$space.1",pb="$space.1",
			ref=ref,
			ui.show(header,function()
				return ui.row {w_full=true,items="center",h=24,
					ds.Button {size="xs",tone="ghost",px="$space.1",label="Toggle queued messages",
						on_click=function()folded:set(not folded:peek())end,
						ds.Icon{name=function()return if folded:get() then "alt-arrow-right" else "alt-arrow-down" end,size=12},
						ui.text {function()return tostring(#items()).." messages" end,text_size="$font.size.xs"}},
					ui.div {grow=1}, batch(),
				}
			end),
			ui.show(expanded,function()
				return ui.scroll { id="delivery-scroll", w_full=true, overscroll="contain",
					h=function()return math.min(content(),resize.limit())end,
					ui.column {w_full=true,shrink=0,ref=inner,group("steer"),group("queue")} }
			end),
			resize.handle,
			ui.div {w_full=true,h=1,bg="$border.subtle"},
		}
	end)
end

-- The main composer edits one server item at a time. Keep the unsent draft
-- and the edit in different states: only an acknowledged change ends editing.
function M.edit_props(state, current, cmd, finish, allowed)
	local feedback = require("@app/screens/chat/feedback_voice")
	local item = current()
	local owner = state:peek().token
	local slot = "queue-" .. item.id
	local body = ui.use_state(item.text)
	local function pending()
		return owner ~= state:get().token or feedback.pending(slot)
	end
	local function save()
		local row = current()
		if pending() or not allowed() or not row or row.id ~= item.id then return end
		cmd("edit", {id=item.id, text=body:peek()})
		if body:peek() == item.text then finish() end
	end
	local function cancel()
		local row = current()
		if not pending() and row and row.id == item.id then finish(true) end
		return true
	end
	local field = {
		value = body,
		reply = {scope="queue", key=item.id, button="queue-attach-" .. item.id},
	}
	local recovery = feedback.prepare(field, slot, true, nil, {queue=item.id})
	local previews = require("@app/screens/chat/pastes").previews({
		state = state,
		button = function(label, fn)
			return ds.Button {label, size="xs", tone="ghost", on_click=fn}
		end,
	}, body, function() return item.pastes end)
	return {
		editor_id = "delivery-edit", value = field.value,
		on_editor_key = field.on_key, on_escape = cancel,
		on_files = field.media.drop, drop_overlay = false,
		edit = {
			save = save, media = field.media,
			button = ds.Button {"Save", id="delivery-save", size="sm", shape="pill", on_click=save, disabled=pending},
		},
		dictation = {
			editor = field.input_ref, on_caret = field.voice_caret,
			on_focus = function() field.on_focus_change(true) end,
			on_blur = function() field.on_focus_change(false) end,
			mic = function() return field.trailing end,
		},
		draft_preview = ui.column {w_full=true, px="$space.3", pt="$space.1",
			ui.row {w_full=true, items="center", gap="$space.1",
				ds.Icon {name="pen", size=14},
				ui.text {"Editing queued message", text_size="$font.size.sm", grow=1, truncate=true},
				ds.Button {"Cancel", size="sm", tone="ghost", on_click=cancel, disabled=pending},
			},
			if item.media then ui.text {table.concat(item.media," · "), text_size="$font.size.xs"} else nil,
			previews, recovery,
		},
	}
end

return M
