-- Question drafts and media stay with the original Jcode session and offer.
local ds = require("@ds")
local M = {}
local function title(text)
    return ds.Text { text, style="body", weight="$font.weight.semibold", wrap=true, w_full=true }
end
local function note(text)
    return ds.Text { text, style="caption", tone="secondary", wrap=true, selectable=true, w_full=true }
end
local function column(...)
    return ui.column { w_full=true, gap="$space.2", ... }
end
local function row(...)
    return ui.row { w_full=true, gap="$space.1", flex_wrap=true, items="center", ... }
end
local function card(...)
    return ui.column { p="$space.3", w_full=true, gap="$space.2", rounded="$radius.md", bg="$surface.overlay", ... }
end
local function each(get,build,key)
    return ui.each(ui.computed(get),build,{key=key,gap="$space.2",w_full=true})
end
local function field(value,label,autofocus,input_id)
    return ds.TextField {value=value,placeholder=label,autofocus=autofocus,input_id=input_id,w_full=true}
end
local destinations = ui.shared("astra.voice.comments", {})
local function pending(c,d)
    local s=c.state:get()
    local t=destinations:get()[s.token]
    return t~=nil and t.source==d.source and (t.decision==d.stamp or t.stamp==d.stamp)
        and (s.recording or s.j.transcribing or (s.j.transcript~=nil and t.clip==s.j.transcript_id))
end

-- Capture both the visible root and the actual owner before binding controls.
-- Never substitute the current tab for the attachment that offered the choice.
local function actions(c,d)
    local token = c.state:peek().token
    local function invoke(arg)
        if c.state:peek().token ~= token then return end
        arg.source = d.source
        ui.invoke("astra",{token=token,op="decision",arg=arg})
    end
    local function submit(value)
        if pending(c,d) then return end
        value.id,value.stamp,value.revision = d.id,d.stamp,d.revision
        invoke({kind="decide",votes={value}})
    end
    return invoke,submit
end

-- Only recording inside this comment assigns a clip to it. The shared
-- destination has no transcript or question text, and is never persisted.
local Capture = require("@app/screens/chat/voice_capture")
local function destination(s)
    local t=destinations:get()[s.token]
    if not t or not s.j then return nil end
    if s.j.transcript and t.clip~=s.j.transcript_id then return nil end
    return t
end

local function commentField(c,d,text,label,slot,editor)
    local token=c.state:peek().token
    local id=d.stamp.."-"..slot
    local fieldId="comment-"..id
    local binding
    local props={value=text,placeholder=label,input_id=fieldId,w_full=true,
        size=if editor then "sm" else "md",on_key=editor and editor.on_key,
        input_ref=editor and editor.ref,autofocus=editor and editor.autofocus}
    if editor and editor.sensitive then return ds.TextField(props) end
    if editor and editor.reply then
        require("@app/screens/chat/feedback_media").prepare(props,editor.reply,false,function() return pending(c,d) end)
    end
    local function matches()
        local s=c.state:get()
        if token~=s.token or (c.panel:get()~="Decision" and not require("@app/screens/shell/view").inline_answer()) then return false end
        for _,item in ipairs(s.j.decisions or {}) do
            if item.stamp==d.stamp and item.source==d.source and not item.blocked then return true end
        end
        return false
    end
    local function supported()
        local s=c.state:get()
        return matches() and not s.managed and s.j.online and not s.j.read_only and c.has("transcribe_v1")
    end
    local function active()
        local t=destination(c.state:get())
        return t~=nil and t.stamp==d.stamp and t.source==d.source and t.slot==slot and supported()
    end
    local function assign(clip)
        local targets=table.clone(destinations:peek())
        targets[token]=if clip then {source=d.source,stamp=d.stamp,slot=slot,clip=clip} else nil
        destinations:set(targets)
    end
    local function record()
        local s=c.state:peek()
        if not supported() or s.recording or s.j.transcribing or s.j.transcript then return end
        binding.focus()
        assign((s.j.transcript_id or 0)+1)
        c.fire("voice",{action="record",field=fieldId,editor=binding.key,decision=d.stamp,source=d.source,live=Capture.live(s)})
    end
    local function recording() return active() and c.state:get().recording==true end
    local function waiting() return active() and c.state:get().j.transcribing==true end
    local function cancel()
        if waiting() then Capture.discard(c.state:peek(),c.cmd) return end
        if not recording() then return end
        c.fire("voice",{action="cancel",field=fieldId})
        assign(nil)
    end
    local function finish()
        if recording() then c.fire("voice",{action="finish",field=fieldId}) end
    end
    binding=Capture.bind(props,fieldId,recording,waiting,function()
        if recording() then finish() else record() end
    end,cancel)
    props.trailing=Capture.controls {
        owner=binding, recording=recording, waiting=waiting, enabled=function()
            local s=c.state:get()
            return supported() and not s.recording and not s.j.transcribing and not s.j.transcript
        end,
        mic="record-"..id,finish="finish-"..id,cancel="cancel-"..id,pending="voice-discard-pending",
        label="Record comment",start=record,stop=finish,discard=cancel,
        tooltip=function()return if Capture.live(c.state:get()) then "Dictate live with Soniox" else "Record comment" end,
    }
    ui.on_cleanup(function()
        local s=c.state:peek()
        local t=destinations:peek()[token]
        if token==s.token and t and t.stamp==d.stamp and t.slot==slot and s.recording then
            c.fire("voice",{action="cancel",field=fieldId})
            assign(nil)
        end
    end)
    binding.receive(active,c.cmd)
    return ui.column { w_full=true,
        if props.media then ds.TextArea(props) else ds.TextField(props),
        Capture.recovery(fieldId,binding.key,supported,record),
    }
end

-- An editable question can have a private local draft. Permissions and
-- submitted answers never survive a change of attachment.
local drafts={}
local desktop=ui.shared("astra",{})
local function draftKey(s,d)
    -- A parent can see several connections to the same worker. A saved
    -- worker draft is restored by its owner, never by a sibling connection.
    local worker=if d.source~=s.token then d.source else ""
    return ui.json.encode({s.id,s.bookmark_key or "",s.j.host_id or "",s.j.session_id or "",d.owner,d.id,worker})
end
ui.effect(function()
    local s=desktop:get()
    if not next(drafts) or not s.j then return end
    local pending={}
    for _,d in ipairs(s.j.decisions or {}) do
        if d.kind=="question" and not d.blocked then pending[draftKey(s,d)]=true end
    end
    -- Even a closed panel must forget a settled or withdrawn request. A
    -- fresh attachment can publish its session before pending asks arrive.
    local now=os.time()
    for key,draft in pairs(drafts) do
        if draft.token==s.token and s.j.online and s.j.session_id then
            if pending[key] then draft.seen=now else drafts[key]=nil end
        elseif now-draft.seen>3600 then
            drafts[key]=nil
        end
    end
end)
-- An ordinary ask can be refreshed with its options in a different order.
-- Labels own the notes and selections. Never guess through a wording change,
-- duplicate label, field change, or approval.
local function orderedQuestions(d)
    if d.layout or #d.fields>0 then return nil end
    local questions={}
    for i,q in ipairs(d.questions) do
        local options=table.clone(q.options)
        table.sort(options,function(a,b)return a.label<b.label end)
        for k=2,#options do
            if options[k-1].label==options[k].label then return nil end
        end
        questions[i]={q.question,q.header or "",q.multi_select==true,q.allow_other==true,options}
    end
    return ui.json.encode({d.title,d.requester or "",questions})
end

local function questionDraft(c,d)
    local s=c.state:peek()
    if d.kind~="question" or s.managed or s.j.read_only or not s.j.online then return nil end
    local key=draftKey(s,d)
    local shape=ui.json.encode({d.revision,d.title,d.requester or "",d.questions,d.choices,d.fields,d.layout})
    local ordered=orderedQuestions(d)
    local old=drafts[key]
    local refresh=old and ordered and old.ordered==ordered and d.revision>old.revision
        and s.token==old.token and d.source==old.source
    local attached=old and old.token==s.token and old.source==d.source and old.stamp==d.stamp
    local reconnect=old and not d.saved_input and (s.j.local_owner or s.j.host_id)
        and old.token~=s.token and old.source==old.token and d.source==s.token
    local same=old and old.shape==shape and (attached or reconnect)
    local inputs=if same or refresh then old.inputs else {}
    drafts[key]={shape=shape,inputs=inputs,token=s.token,source=d.source,stamp=d.stamp,seen=os.time(),
        ordered=ordered,revision=d.revision}
    return inputs
end

-- Keep labels, option values and field names out of the profile. The worker
-- verifies the complete offer before exposing the saved positions.
local function choiceValue(value,options,mode,restore)
    if not options then return value end
    local function map(v)
        for i,option in ipairs(options) do
            local item=if mode=="selected" then option.label else option.value
            if restore and i==v then return item end
            if not restore and item==v then return i end
        end
        return nil
    end
    if mode=="choice" then
        if restore then return map(value) end
        return map(value) or 0
    end
    local list={}
    if type(value)=="table" then
        for _,v in ipairs(value) do
            local item=map(v)
            if item~=nil then table.insert(list,item) end
        end
    end
    return if restore or #list>0 then list else 0
end

local function inputState(c,d)
    local saved,token=d.saved_input,c.state:peek().token
    return function(inputs,key,initial,slot,options,mode)
        if inputs and inputs[key]~=nil then initial=inputs[key]
        elseif saved and slot and saved[slot]~=nil and not (mode=="choice" and inputs and inputs["cleared:"..key]) then
            initial=choiceValue(saved[slot],options,mode,true)
        end
        local state=ui.use_state(initial)
        local before=state:peek()
        if inputs then ui.effect(function()
            local v=state:get()
            inputs[key]=v
            if before==v or not saved or not slot or c.state:peek().token~=token then return end
            before=v
            ui.invoke("astra",{token=token,op="ask_draft",arg={kind="ask_draft",source=d.source,
                stamp=d.stamp,key=slot,value=choiceValue(v,options,mode,false)}})
        end) end
        return state
    end
end

local Ask = require("@app/screens/chat/ask_window")

local function direct(c,d,submit,first)
    local comment=ui.use_state("")
    local confirming=ui.use_state("")
    local refs,options={},{}
    for i,choice in ipairs(d.choices) do
        local ref=ui.ref()
        refs[i]=ref
        local function pick()
            if pending(c,d) then return end
            if d.kind=="computer_use" then confirming:set(choice)
            else submit({choice=choice,comment=comment:peek()}) end
        end
        local function navigate(e)
            local nextIndex=if e.key=="ArrowDown" then i+1 elseif e.key=="ArrowUp" then i-1 else nil
            if nextIndex then
                local nextRef=refs[nextIndex]
                if nextRef and nextRef:peek() then nextRef:peek():focus() end
                return true
            end
            if e.key=="Enter" or e.key==" " then pick() return true end
            return false
        end
        table.insert(options,ds.Button {choice,label=choice,id=if first then "choice-"..i else "choice-"..d.stamp.."-"..i,
            ref=ref,tone="secondary",size="sm",w_full=true,on_click=pick,on_key=navigate,
            disabled=function()return pending(c,d)end})
        if d.kind=="routing" then
            if #choice>40 then table.insert(options,note(choice)) end
        elseif d.questions[1] then
            local opt=d.questions[1].options[i]
            if opt and opt.description then table.insert(options,note(opt.description)) end
        end
    end
    return column(
        column(table.unpack(options)),
        if d.kind~="routing" then commentField(c,d,comment,"Add a comment","direct") else nil,
        ui.show(function()return confirming:get()~="" end,function()
            return card(title(function()return "Confirm · "..confirming:get()end),
                note("Applies only to the Mac and session shown above."),
                row(c.button("Back",function()confirming:set("")end),
                    c.button("Confirm decision",function()
                        local value=confirming:peek()
                        if value~="" then submit({choice=value,comment=comment:peek(),confirm_computer=true}) end
                        confirming:set("")
                    end,"secondary","confirm-computer-decision",function()return pending(c,d)end)))
        end))
end

local function originOf(c,d)
    if d.requester and d.requester~="" then return d.requester end
    local j=c.j()
    for _,w in ipairs(j.workers or {}) do
        if w.session_id==d.owner and w.agent_label then return w.agent_label end
    end
    for _,r in ipairs(j.catalog or {}) do
        if r.id==d.owner and r.title then return r.title end
    end
    return if d.owner~=j.session_id then d.owner else c.state:get().name
end

local Decision=ui.component(function(p)
    local c,d,now=p.c,p.d,p.now
    local invoke,submit=actions(c,d)
    local names={question="Question",mcp_approval="Tool request",worker_mcp_approval="Worker request",
        routing="Choose a route",computer_use="Computer access",hook_approval="Tool request",premium_spawn="Worker request"}
    local function origin() return originOf(c,d) end
    if d.kind=="question" and not d.blocked then
        return Ask { c=c,d=d,now=now,invoke=invoke,submit=submit,tasks=p.tasks,move=p.move,
            first=p.tasks~=nil or d.stamp==c.state:peek().j.decisions[1].stamp,
            inputs=questionDraft(c,d),inputState=inputState(c,d),
            pending=function()return pending(c,d)end,origin=origin,comment=commentField }
    end
    local nodes={ui.row {w_full=true,items="center",gap="$space.2",
        ds.Text {names[d.kind] or "Request",tone="secondary",style="caption",shrink=0},
        ds.Text {origin,wrap=true,grow=1,min_w=0,style="caption",weight="$font.weight.semibold",
            tooltip=d.owner.." · revision "..d.revision},
    }}
    if d.title~="" then
        local line,body=string.match(d.title,"^([^\n]+)\n(.+)$")
        table.insert(nodes,title(line or d.title))
        if body then table.insert(nodes,note(body)) end
    end
    if d.kind=="routing" and not d.blocked then
        local Routes=require("@app/screens/chat/routes")
        -- A coordinator may display a worker's question. Never borrow the
        -- coordinator's accounts to explain a different session's gate.
        local function unavailable()
            local owner=now:get().route_owner or (if c.j().session_id==d.owner then c.j() else nil)
            if not owner then return {} end
            local holds={}
            for _,a in ipairs(Routes.picker(owner,owner.model)) do
                if not table.find(d.gate_accounts or {},a.id) then
                    table.insert(holds,a.id.." · "..(a.reason or "Not offered for this turn"))
                end
            end
            return holds
        end
        table.insert(nodes,each(unavailable,function(reason)return note(reason)end,function(reason)return reason end))
    end
    table.insert(nodes,ui.show(function()return now:get().issue~=nil and d.source~=c.state:get().token end,function()
        return note(function()return now:get().issue or "" end)
    end))
    if not d.blocked then
        local first=d.stamp==c.state:peek().j.decisions[1].stamp
        table.insert(nodes,direct(c,d,submit,first))
    end
    return card(table.unpack(nodes))
end)

-- Group only typed tool approvals on the same attachment. Editing the group
-- freezes the offered choices and all their stamps until the user submits.
local Review=ui.component(function(p)
    local c,items=p.c,p.items
    local invoke=actions(c,items[1])
    local selected=ui.use_state({})
    local choices={}
    for i,d in ipairs(items) do
        table.insert(choices,note((d.requester or d.owner).." · "..d.title))
        local buttons={}
        for _,choice in ipairs(d.choices) do
            table.insert(buttons,c.button(function()
                return (if selected:get()[i]==choice then "✓ " else "")..choice
            end,function()
                local nextList=table.clone(selected:peek())
                nextList[i]=choice
                selected:set(nextList)
            end,"secondary"))
        end
        table.insert(choices,row(table.unpack(buttons)))
    end
    local function all(kind)
        local list={}
        for i,d in ipairs(items) do
            local n=table.find(d.questions[1].approval.choices,kind)
            if not n then return end
            list[i]=d.choices[n]
        end
        return list
    end
    local allow,deny=all("allow_once"),all("deny")
    local function complete()
        for i=1,#items do if selected:get()[i]==nil or pending(c,items[i]) then return false end end
        return true
    end
    return card(title("Review "..#items.." tool approvals"),
        row(if deny then c.button("Select deny for all",function()selected:set(deny)end) else nil,
            if allow then c.button("Select allow once for all",function()selected:set(allow)end) else nil),
        column(table.unpack(choices)),
        ui.show(complete,function()
            return c.button("Submit reviewed choices",function()
                if not complete() then return end
                local votes={}
                for i,d in ipairs(items) do
                    votes[i]={id=d.id,stamp=d.stamp,revision=d.revision,choice=selected:peek()[i]}
                end
                invoke({kind="decide",votes=votes})
            end,"accent","submit-approvals")
        end))
end)

-- Multiple pending requests remain independent. Replacing a request
-- invalidates its callbacks, even if its visible wording stayed the same.
function M.composer(c)
    local view = require("@app/screens/shell/view")
    local selected = ui.use_state("")
    local function identity(d)
        return c.state:get().token.."/"..(d.source or "").."/"..d.stamp
    end
    local function current()
        local j = c.j()
        if not j or not j.decisions then return nil, 0 end
        for i,d in ipairs(j.decisions) do
            if identity(d)==selected:get() then return d,i end
        end
        return j.decisions[1],1
    end
    ui.effect(function()
        if not view.inline_answer() then return end
        local d=current()
        if d and identity(d)~=selected:peek() then selected:set(identity(d)) end
    end)
    local function key()
        if not view.inline_answer() then return nil end
        local d = current()
        return identity(d)
    end
    return ui.presence(key,function(id)
        local d = current()
        -- Leaving an in-flight feedback field retires its destination. The
        -- shared voice preview still offers discard in the original chat.
        local function locked()
            local s=c.state:get()
            local t=destination(s)
            return pending(c,d) and not (s.j.transcribing and t and t.feedback)
        end
        local function move(by)
            if key()~=id or locked() then return end
            local _,i=current()
            local nextRequest=c.j().decisions[i+by]
            if nextRequest then selected:set(identity(nextRequest)) end
        end
        local function tasks()
            local names=ui.computed(function()
                local list,counts={},{}
                for _,r in ipairs(c.j().decisions) do
                    local q=r.questions[1]
                    local name=originOf(c,r)
                    if not name or name=="" or name==r.owner or (not r.requester and r.owner==c.j().session_id) then
                        name=if r.title and r.title~="" then r.title else (q and q.question) or "Request"
                    end
                    name=string.match(name,"[^\n]+") or "Request"
                    counts[name]=(counts[name] or 0)+1
                    table.insert(list,{key=identity(r),stamp=r.stamp,name=name})
                end
                for i,item in ipairs(list) do
                    if counts[item.name]>1 then item.name=i.." · "..item.name end
                end
                return list
            end)
            return ui.scroll_x {id="ask-tasks",grow=1,basis=0,min_w=0,h=28,wheel_across=true,
                fade_x={6,8},fade_overflow=true,
                ui.each(names,function(item)
                    local active=item.key==id
                    return ui.row {id="ask-task-"..item.stamp,role="tab",label=item.name,tooltip=item.name,
                        selected=active,disabled=locked,focus_on_press=false,
                        h=26,max_w=168,px="$space.2",rounded="$radius.md",items="center",cursor="pointer",
                        bg=if active then "$zeron.selected.flat.bg" else "#00000000",hover={bg="$hover"},
                        on_mount=if active then function(el) el:scroll_into_view {block="nearest",animate=false} end else nil,
                        on_click=function()
                            if key()==id and not locked() then selected:set(item.key) end
                        end,
                        ds.Text {item.name,style="label",tone=if active then "primary" else "secondary",
                            truncate=true,min_w=0},
                    }
                end,{key=function(item)return item.key.."/"..item.name end,direction="row",gap="$space.1",
                    role="tablist",label="Requests",items="center"}),
            }
        end
        local now=ui.computed(function()return current() or d end)
        return Decision {c=c,d=d,now=now,tasks=tasks,move=move}
    end,{w_full=true})
end

function M.decisions(c)
    local function groups()
        local lists,result={},{}
        for _,d in ipairs(c.j().decisions) do
            if d.groupable and not d.blocked and d.source then
                local group=lists[d.source] or {items={},key=d.source}
                group.key=group.key.."/"..d.stamp
                table.insert(group.items,d)
                lists[d.source]=group
            end
        end
        for _,group in pairs(lists) do if #group.items>1 then table.insert(result,group) end end
        return result
    end
    return ui.scroll {grow=1,min_h=0,w_full=true,
        column(ui.show(function()return #c.j().decisions==0 end,function()
            return note(function()return c.j().decision_notice or "No pending decisions"end)
        end),
        each(groups,function(group)
            local open=ui.use_state(false)
            return column(c.button("Review "..#group.items.." together",function()open:toggle()end,"secondary"),
                ui.show(function()return open:get()end,function()return Review {c=c,items=group.items}end))
        end,function(group)return group.key end),
        ui.presence(function()return c.state:get().token end,function()
            return each(function()return c.j().decisions end,function(d,_,now)
                return Decision {d=d,c=c,now=now}
            end,function(d)return (d.source or "").."/"..d.stamp..tostring(d.blocked)end)
        end))
    }
end

local pinned = ui.persist("chat.jcode.pinned_todos", {})
local function todoList(c)
    local function items()
        return (c.j().todos or {}).todos or {}
    end
    local function isPinned()
        local key=c.state:get().bookmark_key
        return key~=nil and pinned:get()[key]==true
    end
    local function toggle()
        local key=c.state:peek().bookmark_key
        if key then
            local nextPins=table.clone(pinned:peek())
            nextPins[key]=if nextPins[key] then nil else true
            pinned:set(nextPins)
        end
    end
    local expanded=ui.use_state(isPinned())
    return ui.show(function()return #items()>0 end,function()
        return column(row(c.button(function()return "Tasks   "..#items()end,function()expanded:toggle()end,"secondary"),
            c.button(function()return if isPinned() then "Unpin tasks" else "Pin tasks" end,function()
                toggle()
                expanded:set(isPinned())
            end)),
            ui.show(function()return expanded:get() or isPinned() end,function()
                return each(items,function(_,_,now)
                    return card(title(function()return now:get().content end),
                        note(function()
                            local task=now:get()
                            local parts={task.status}
                            if task.stage then table.insert(parts,"Phase "..task.stage) end
                            if task.group then table.insert(parts,task.group) end
                            if task.assigned_to then table.insert(parts,task.assigned_to) end
                            if task.waiting_reason then table.insert(parts,task.waiting_reason) end
                            return table.concat(parts," · ")
                        end))
                end,function(task)return task.id end)
            end))
    end)
end

local function activeDescendant(j,worker)
    local parents={}
    for _,w in ipairs(j.workers or {}) do
        parents[w.session_id]=w.parent_session_id
    end
    local seen,id={},worker.session_id
    while id and not seen[id] do
        seen[id]=true
        id=parents[id]
        if id and id==j.session_id then return true end
    end
    return false
end

local Grant=ui.component(function(p)
    local c,source=p.c,p.source
    local token=c.state:peek().token
    local target=source:peek().session_id
    local version=ui.use_state(c.state:peek().j.swarm_version)
    local labels={"Max agents","Depth","Tool calls","Runtime (seconds)","Allowed models","Allowed profiles"}
    local function defaults()
        local grant=source:peek().spawn_grant or {}
        local rights,limits=grant.spawn or {},grant.limits or {}
        return {tostring(rights.max_agents or 0),tostring(rights.depth or 0),tostring(limits.tool_calls or ""),
            tostring(limits.runtime_secs or ""),table.concat(rights.models or {},", "),table.concat(rights.profiles or {},", ")}
    end
    local initial=defaults()
    local values,nodes={},{}
    for i,name in ipairs(labels) do
        values[i]=ui.use_state(initial[i])
        table.insert(nodes,column(note(name),field(values[i],name,false,"limit-"..i)))
    end
    local function stale()
        return c.state:get().token~=token or c.j().swarm_version~=version:get()
    end
    return column(note("Zero is an explicit limit. Blank time and calls clear the corresponding cap. Separate model and profile names with commas. Empty lists inherit the parent policy."),
        column(table.unpack(nodes)),
        ui.show(stale,function()
            return column(note("The swarm changed. Reload the current limits before applying edits."),
                c.button("Reload limits",function()
                    for i,value in ipairs(defaults()) do values[i]:set(value) end
                    version:set(c.j().swarm_version)
                end))
        end),
        ui.show(function()return not stale() end,function()
            return c.button("Apply limits",function()
                if stale() then return end
                local result={}
                for i,value in ipairs(values) do result[i]=value:peek() end
                c.cmd("set_grant",{target=target,version=version:peek(),values=result})
            end,"secondary","apply-worker-grant")
        end))
end)

-- Key the inputs to both the tab and its attached worker. The side panel
-- stays mounted while the active tab changes.
local function budget(c)
    local function targets()
        local s=c.state:get()
        local j=s.j
        if not j.local_owner or not c.has("worker_budget_v1") or not j.session_id then return {} end
        return {{token=s.token,id=j.session_id}}
    end
    return each(targets,function(target)
        local function current()
            local s=c.state:peek()
            return s.token==target.token and s.j.session_id==target.id and s.j.local_owner
        end
        local function loaded()return c.j().worker_budget~=nil end
        local function read()
            if current() then c.cmd("worker_budget",{target=target.id}) end
        end
        return card(ui.row {w_full=true,items="center",gap=8,
            ds.Text {"Worker limits",weight="$font.weight.semibold",grow=1,min_w=0},
            c.button(function()return if loaded() then "Refresh" else "Read limits" end,read,"ghost","refresh-worker-budget")},
            ui.show(loaded,function()
                local inputs={ui.use_state(""),ui.use_state(""),ui.use_state("")}
                local attempted=ui.use_state(false)
                local function metric(i,key,label,id)
                    local function usage()
                        local m=(c.j().worker_budget or {})[key]
                        if not m or m.used==nil then return "—" end
                        if not m.limit then return tostring(m.used) end
                        return m.used.." / "..m.limit
                    end
                    return ui.row {w_full=true,gap=8,items="center",
                        ds.Text {label,style="caption",grow=1,min_w=0,wrap=true},
                        ui.show(function()
                            local m=(c.j().worker_budget or {})[key]
                            return m~=nil and m.limit~=nil and m.used~=nil and m.used>=m.limit
                        end,function()
                            return ds.Text {"Limit reached",tone="danger",style="caption"}
                        end),
                        ds.Text {usage,style="caption",tone="secondary",shrink=0},
                        ds.TextField {value=inputs[i],name="Add "..label,placeholder="+ 0",inputmode="numeric",
                            input_id="extra-worker-"..id,w=82,size="sm"}}
                end
                local function validate()
                    local amounts={}
                    for i,input in ipairs(inputs) do
                        local value=input:get()
                        local n=if value=="" then 0 else string.match(value,"^%d+$") and tonumber(value)
                        if not n or n>4294967295 then
                            return nil,"Enter a whole number up to 4,294,967,295."
                        end
                        amounts[i]=n
                    end
                    if amounts[1]+amounts[2]+amounts[3]==0 then return nil,"Enter an amount to add." end
                    return amounts,""
                end
                local function errorText()
                    if not attempted:get() then return "" end
                    local _,message=validate()
                    return message
                end
                local function apply()
                    if not current() or not loaded() then return end
                    local amounts=validate()
                    attempted:set(amounts==nil)
                    if not amounts then return end
                    c.cmd("extend_worker",{target=target.id,calls=amounts[1],seconds=amounts[2],requests=amounts[3]})
                    for _,input in ipairs(inputs) do input:set("") end
                end
                return column(
                    metric(1,"tool_calls","Tool calls","calls"),
                    metric(2,"runtime_secs","Seconds","seconds"),
                    metric(3,"requests","Requests","requests"),
                    ui.show(function()return errorText()~="" end,function()
                        return ds.Text {errorText,tone="danger",style="caption",wrap=true,w_full=true}
                    end),
                    ui.row {w_full=true,justify="end",c.button("Extend limits",apply,"secondary","extend-worker-budget")})
            end))
    end,function(t)return t.token.."/"..t.id end)
end

local ended={completed=true,stopped=true,superseded=true,interrupted=true,failed=true,
    finished=true,cancelled=true,done=true,closed=true}
local workers = require("@app/screens/chat/swarm").members

local function workerSummary(v)
    local meta=v.worker or {}
    local lines={v.path}
    local state={v.status}
    if meta.phase then table.insert(state,meta.phase) end
    if meta.tool then table.insert(state,meta.tool) end
    if v.model or meta.model then table.insert(state,v.model or meta.model) end
    if v.effort or meta.effort then table.insert(state,"Effort · "..(v.effort or meta.effort)) end
    if meta.input_tokens then table.insert(state,meta.input_tokens.." in") end
    if meta.output_tokens then table.insert(state,meta.output_tokens.." out") end
    table.insert(lines,table.concat(state," · "))
    if v.working_dir then table.insert(lines,v.working_dir) end
    local grant=v.spawn_grant
    if grant then
        local rights=grant.spawn or {}
        local limits=grant.limits or {}
        local bounds=if (rights.depth or 0)>0 and (rights.max_agents or 0)>0
            then {rights.max_agents.." agents","depth "..rights.depth} else {"No spawn"}
        if limits.tool_calls then table.insert(bounds,limits.tool_calls.." calls") end
        if limits.runtime_secs then table.insert(bounds,limits.runtime_secs.." seconds") end
        table.insert(lines,table.concat(bounds," · "))
    end
    return table.concat(lines,"\n")
end

function M.swarm(c)
    local function group(name,finished)
        local expanded=ui.use_state(not finished)
        local function items()
            local rows={}
            local j=c.j()
            for _,v in ipairs(workers(j)) do
                local done=ended[string.lower(v.status or "")]==true
                if done==finished and v.session_id~=j.session_id then table.insert(rows,v) end
            end
            return rows
        end
        return ui.show(function()return #items()>0 end,function()
            return column(c.button(function()return (if expanded:get() then "⌄  " else "›  ")..name.."   "..#items()end,
                function()expanded:toggle()end,"secondary","work-"..string.lower(string.gsub(name," ","-"))),
                ui.show(function()return expanded:get()end,function()
                    return each(items,function(w,_,now)
                        local editing=ui.use_state(false)
                        return card(c.button(w.agent_label or w.session_id,function()c.open(w.session_id)end,"secondary"),
                            note(function()return workerSummary(now:get())end),
                            if not finished then ui.show(function()
                                return c.j().local_owner and activeDescendant(c.j(),now:get())
                            end,function()return c.button("Edit limits",function()editing:toggle()end,"ghost","grant-"..w.session_id)end) else nil,
                            ui.show(function()return editing:get() and c.j().local_owner end,function()
                                return Grant {c=c,source=now}
                            end))
                    end,function(w)return c.state:get().token.."/"..w.session_id end)
                end))
        end)
    end
    return column(ui.show(function()return c.state:get().root~=nil end,function()
        return c.button("Root chat",function()local id=c.state:peek().root if id then c.open(id) end end,"secondary")
    end),ui.show(function()return c.j().worker_notice~=nil end,function()
        return note(function()return c.j().worker_notice or "" end)
    end),
    todoList(c),group("Workers",false),group("Completed workers",true),
    require("@app/screens/chat/results").tasks(c,true),
    budget(c),
    ui.show(function()return c.has("todo_state") end,function()
        return c.button("Refresh task list",function()c.cmd("details",{panel="todos"})end)
    end))
end

return M
