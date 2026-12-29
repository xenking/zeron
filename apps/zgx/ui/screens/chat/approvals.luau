-- Jcode decisions are immutable snapshots scoped to one attachment. Only
-- the native picker can bind image data, and no answer is persisted.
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
local function choose(state,label,multi)
    local list = if multi then table.clone(state:peek()) else {}
    local i = table.find(list,label)
    if i then table.remove(list,i) else table.insert(list,label) end
    state:set(list)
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

-- Only explicit comment recording or selection claims a clip. The shared
-- destination has no transcript or question text, and is never persisted.
local VoicePreview = require("@app/screens/chat/voice_preview")
local feedback = require("@app/screens/chat/feedback_voice")
local function destination(s)
    local t=destinations:get()[s.token]
    if not t or not s.j then return nil end
    if s.j.transcript and t.clip~=s.j.transcript_id then return nil end
    return t
end

local function commentField(c,d,text,label,slot)
    local token=c.state:peek().token
    local id=d.stamp.."-"..slot
    local fieldId="comment-"..id
    local function matches()
        local s=c.state:get()
        if token~=s.token or c.panel:get()~="Decision" then return false end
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
        assign((s.j.transcript_id or 0)+1)
        c.fire("voice",{action="record",field=fieldId,decision=d.stamp,source=d.source})
    end
    local function cancel()
        if not active() or not c.state:peek().recording then return end
        c.fire("voice",{action="cancel",field=fieldId})
        assign(nil)
    end
    ui.on_cleanup(function()
        local s=c.state:peek()
        local t=destinations:peek()[token]
        if token==s.token and t and t.stamp==d.stamp and t.slot==slot and s.recording then
            c.fire("voice",{action="cancel",field=fieldId})
            assign(nil)
        end
    end)
    return column(
        ds.TextField {value=text,placeholder=label,input_id="comment-"..id,w_full=true,
            trailing=ui.show(function()
                local s=c.state:get()
                return supported() and not s.recording and not s.j.transcribing and not s.j.transcript
            end,function()
                return ds.IconButton {id="record-"..id,icon="microphone",label="Record comment",
                    tooltip="Record comment",tone="quiet",size="sm",on_click=record}
            end),
        },
        ui.show(function()return active() and c.state:get().recording end,function()
            return row(c.button("Finish recording",function()
                if active() and c.state:peek().recording then c.fire("voice",{action="finish",field=fieldId}) end
            end,"secondary","finish-"..id),c.button("Cancel recording",cancel,"ghost","cancel-"..id))
        end),
        ui.show(function()
            local s=c.state:get()
            return supported() and s.j.transcript~=nil and destination(s)==nil
        end,function()
            return c.button("Review dictation here",function()
                local s=c.state:peek()
                if supported() and s.j.transcript and not destination(s) then
                    assign(s.j.transcript_id)
                    c.fire("voice",{action="claim",field=fieldId,decision=d.stamp,source=d.source,clip=s.j.transcript_id})
                end
            end,"ghost","select-"..id)
        end),
        ui.show(active,function()
            return VoicePreview {state=c.state,text=text,command=c.cmd,active=active}
        end))
end

local function imageButton(c,d,invoke,i,label)
    if not d.can_attach or d.kind~="question" or #d.fields>0 then return nil end
    return c.button("Add image",function()
        invoke({kind="answer_image",stamp=d.stamp,question=i,label=label})
    end,"secondary")
end

local function imageList(c,d,invoke,now)
    return each(function()return now:get().images or {} end,function(image)
        return column(note("Q"..image.question.." · "..(image.label or "Other").." · "..image.name),
            c.button("Remove image",function()
                invoke({kind="remove_answer_image",stamp=d.stamp,image=image.id})
            end))
    end,function(image)return image.id end)
end

-- Only editable question inputs may cross an attachment change. Keep them
-- private to this window. An answer, attachment or permission is never replayed.
local drafts={}
local desktop=ui.shared("astra",{})
ui.effect(function()
    local s=desktop:get()
    if not next(drafts) or not s.j then return end
    local pending={}
    for _,d in ipairs(s.j.decisions or {}) do
        if d.kind=="question" and not d.blocked then pending[d.stamp]=true end
    end
    -- Even a closed panel must forget a settled or withdrawn request. A
    -- fresh attachment can publish its session before pending asks arrive.
    local now=os.time()
    for key,draft in pairs(drafts) do
        if draft.token==s.token and s.j.online and s.j.session_id then
            if pending[draft.stamp] then draft.seen=now else drafts[key]=nil end
        elseif now-draft.seen>3600 then
            drafts[key]=nil
        end
    end
end)
local function questionDraft(c,d)
    local s=c.state:peek()
    if d.kind~="question" or s.managed or s.j.read_only or not s.j.online then return nil end
    local key=ui.json.encode({s.id,d.owner,d.id})
    local shape=ui.json.encode({s.bookmark_key,s.j.host_id or "",s.j.session_id,
        d.revision,d.title,d.questions,d.choices,d.fields})
    local old=drafts[key]
    local inputs=if old and old.shape==shape then old.inputs else {}
    drafts[key]={shape=shape,inputs=inputs,stamp=d.stamp,token=s.token,seen=os.time()}
    return inputs
end

local function inputState(inputs,key,initial)
    local state=ui.use_state(if inputs and inputs[key]~=nil then inputs[key] else initial)
    if inputs then ui.effect(function()inputs[key]=state:get()end) end
    return state
end

local function widget(c,f,values,nodes,focus,d,inputs)
    local name=f.label..(if f.required then " *" else "")
    if f.kind=="toggle" then
        local checked=inputState(inputs,f.id,f.initial==true)
        table.insert(nodes,row(ds.Switch {label=name,value=checked},ds.Text {name,wrap=true,grow=1}))
        values[f.id]=function()return checked:peek()end
    elseif f.kind=="choice" or f.kind=="multiple" then
        local multiple=f.kind=="multiple"
        local selected=inputState(inputs,f.id,if multiple then f.initial or {} elseif f.initial then {f.initial} else {})
        table.insert(nodes,title(name))
        for _,opt in ipairs(f.options) do
            table.insert(nodes,c.button(function()
                return (if table.find(selected:get(),opt.value) then "✓ " else "")..opt.label
            end,function()choose(selected,opt.value,multiple)end,"secondary"))
        end
        values[f.id]=function()
            local list=selected:peek()
            return if #list==0 then nil elseif multiple then list else list[1]
        end
    else
        local text=inputState(inputs,f.id,if f.initial~=nil then tostring(f.initial) else "")
        table.insert(nodes,title(name))
        local id="decision-"..d.stamp.."-"..f.id
        local multiline=f.kind=="multiline"
        local props={value=text,placeholder=if f.kind=="number" then "Number" else f.label,
            input_id=id,rows=3,max_rows=10,w_full=true,autofocus=focus,dictation=false}
        local spoken=(f.kind=="text" or multiline) and not feedback.sensitive(f.id.." "..f.label)
        table.insert(nodes,if spoken then feedback.field(props,id,multiline,nil,{decision=d.stamp,source=d.source})
            elseif multiline then ds.TextArea(props) else ds.TextField(props))
        values[f.id]=function()
            local raw=text:peek()
            if raw=="" then return nil end
            if f.kind=="number" then return tonumber(raw) or raw end
            return raw
        end
    end
end

local function positional(c,d,invoke,answers,nodes,inputs)
    for i,q in ipairs(d.questions) do
        local selected=inputState(inputs,"selected-"..i,{})
        local other=inputState(inputs,"other-"..i,"")
        local comments={}
        if #d.questions>1 or q.header then table.insert(nodes,note(q.header or "Question "..i)) end
        table.insert(nodes,title(q.question))
        for k,option in ipairs(q.options) do
            local label=option.label
            local comment=inputState(inputs,i.."-"..k,"")
            comments[label]=comment
            table.insert(nodes,c.button(function()
                return (if table.find(selected:get(),label) then "✓ " else "")..label
            end,function()
                choose(selected,label,q.multi_select)
                if not q.multi_select then other:set("") end
            end,"secondary"))
            if option.description then table.insert(nodes,note(option.description)) end
            table.insert(nodes,ui.show(function()return table.find(selected:get(),label)~=nil end,function()
                return column(commentField(c,d,comment,"Comment on "..label,i.."-"..k),imageButton(c,d,invoke,i,label))
            end))
        end
        if q.allow_other then
            table.insert(nodes,feedback.field({value=other,w_full=true,placeholder="Other answer"},
                "answer-"..d.stamp.."-"..i,false,nil,{decision=d.stamp,source=d.source}))
            local button=imageButton(c,d,invoke,i,nil)
            if button then table.insert(nodes,button) end
        end
        answers[i]=function()
            local answer={}
            local labels=selected:peek()
            if other:peek()~="" then answer.other=other:peek() end
            if #labels>0 and (q.multi_select or not answer.other) then
                answer.selected=labels
                local notes={}
                for _,label in ipairs(labels) do
                    local value=comments[label]:peek()
                    if value~="" then notes[label]=value end
                end
                if next(notes) then answer.comments=notes end
            end
            return answer
        end
    end
end

local function direct(c,d,invoke,submit,first,inputs)
    local comment=inputState(inputs,"comment","")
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
            disabled=function()return pending(c,d)end,
            on_mount=if first and i==1 then function(el)el:focus()end else nil})
        if d.kind=="routing" then
            if #choice>40 then table.insert(options,note(choice)) end
        elseif d.questions[1] then
            local opt=d.questions[1].options[i]
            if opt and opt.description then table.insert(options,note(opt.description)) end
            local image=imageButton(c,d,invoke,1,choice)
            if image then table.insert(options,image) end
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

local Decision=ui.component(function(p)
    local c,d,now=p.c,p.d,p.now
    local invoke,submit=actions(c,d)
    local names={question="Question",mcp_approval="Tool request",worker_mcp_approval="Worker request",
        routing="Choose a route",computer_use="Computer access",hook_approval="Tool request",premium_spawn="Worker request"}
    local function origin()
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
    local nodes={ui.row {w_full=true,items="center",gap="$space.2",
        ds.Text {names[d.kind] or "Request",tone="secondary",style="caption",shrink=0},
        ds.Text {origin,wrap=true,grow=1,min_w=0,style="caption",weight="$font.weight.semibold",
            tooltip=d.owner.." · revision "..d.revision},
    }}
    local q=d.questions[1]
    local simple=#d.choices>0 and (d.kind~="question" or (#d.fields==0 and q and not q.multi_select and not q.allow_other))
    if d.title~="" then
        local text=d.title
        -- Multi-answer forms render each question beside its own inputs.
        if d.kind=="question" and not simple and not d.blocked and #d.fields==0 and q then
            local questions={}
            for _,item in ipairs(d.questions) do table.insert(questions,item.question) end
            local repeated=table.concat(questions,"\n")
            if string.sub(text,1,#repeated)==repeated then
                text=string.gsub(string.sub(text,#repeated+1),"^%s+","")
            end
        end
        if text~="" then
            local line,body=string.match(text,"^([^\n]+)\n(.+)$")
            table.insert(nodes,title(line or text))
            if body then table.insert(nodes,note(body)) end
        end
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
        local inputs=questionDraft(c,d)
        if simple then
            table.insert(nodes,direct(c,d,invoke,submit,first,inputs))
        else
            local values,answers={},{}
            if #d.fields>0 then
                for i,f in ipairs(d.fields) do widget(c,f,values,nodes,first and i==1,d,inputs) end
            else
                positional(c,d,invoke,answers,nodes,inputs)
            end
            table.insert(nodes,c.button("Submit answers",function()
                local response={}
                if #answers>0 then
                    local list={}
                    for i,get in ipairs(answers) do list[i]=get() end
                    response.answers=list
                end
                if next(values) then
                    local fields={}
                    for id,get in pairs(values) do fields[id]=get() end
                    if next(fields) then response.fields=fields end
                end
                submit(response)
            end,"accent","submit-"..d.stamp,function()return pending(c,d)end))
        end
        table.insert(nodes,imageList(c,d,invoke,now))
        if d.kind=="question" then
            table.insert(nodes,c.button("Decline",function()submit({decline=true})end,nil,nil,function()return pending(c,d)end))
        end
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

local function budget(c)
    local token=c.state:peek().token
    local target=c.state:peek().j.session_id
    local calls,seconds,requests=ui.use_state(""),ui.use_state(""),ui.use_state("")
    local errorText=ui.use_state("")
    local function amount(field)
        local text=field:peek()
        if text=="" then return 0 end
        if not string.match(text,"^%d+$") then return nil end
        return tonumber(text)
    end
    local function limits()
        local available=c.j().worker_budget
        if not available then return "No usage measurement loaded" end
        local parts={}
        for _,kind in ipairs({"tool_calls","runtime_secs","requests"}) do
            local meter=available[kind]
            if meter and meter.used~=nil then
                local state=if meter.limit and meter.used>=meter.limit then "Limit reached · " else ""
                local bound=if meter.limit then " / "..meter.limit else ""
                table.insert(parts,state..string.gsub(kind,"_"," ").."   "..meter.used..bound)
            end
        end
        return table.concat(parts,"\n")
    end
    return card(title("Worker limits"),note(target or ""),note(limits),
        c.button("Read current limits",function()
            if c.state:peek().token==token then c.cmd("worker_budget",{target=target}) end
        end),field(calls,"More tool calls",false,"extra-worker-calls"),field(seconds,"More seconds"),field(requests,"More requests"),
        note(function()return errorText:get()end),
        c.button("Extend worker limit",function()
            if c.state:peek().token~=token then return end
            local a,b,d=amount(calls),amount(seconds),amount(requests)
            if not a or not b or not d or a+b+d==0 then
                errorText:set("Enter a positive whole amount.")
                return
            end
            errorText:set("")
            c.cmd("extend_worker",{target=target,calls=a,seconds=b,requests=d})
        end,"secondary"))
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

function M.swarm(c,formatted)
    local function group(name,worker,finished)
        local expanded=ui.use_state(not finished)
        local function items()
            local rows={}
            local j=c.j()
            local src=if worker then workers(j) else (j.background or {}).tasks or {}
            for _,v in ipairs(src) do
                local done=ended[string.lower(v.status or "")]==true
                if done==finished and (not worker or v.session_id~=j.session_id) then table.insert(rows,v) end
            end
            return rows
        end
        return ui.show(function()return #items()>0 end,function()
            return column(c.button(function()return (if expanded:get() then "⌄  " else "›  ")..name.."   "..#items()end,
                function()expanded:toggle()end,"secondary","work-"..string.lower(string.gsub(name," ","-"))),
                ui.show(function()return expanded:get()end,function()
                    return each(items,function(w,_,now)
                        local detail=ui.use_state(false)
                        local editing=ui.use_state(false)
                        local link=if worker then c.button(w.agent_label or w.session_id,function()c.open(w.session_id)end,"secondary")
                            else title(w.label or w.task_id)
                        return card(link,
                            note(function()
                                local v=now:get()
                                return if worker then workerSummary(v) else v.status..(if v.stalled then " · stalled" else "")
                            end),
                            row(c.button("Details",function()detail:toggle()end),
                                if worker and not finished then ui.show(function()
                                    return c.j().local_owner and activeDescendant(c.j(),now:get())
                                end,function()return c.button("Edit limits",function()editing:toggle()end,"ghost","grant-"..w.session_id)end) else nil),
                            ui.show(function()return detail:get()end,function()
                                return note(function()return formatted(now:get(),0)end)
                            end),
                            ui.show(function()return editing:get() and c.j().local_owner end,function()
                                return Grant {c=c,source=now}
                            end))
                    end,function(w)return c.state:get().token.."/"..(w.task_id or w.session_id) end)
                end))
        end)
    end
    return column(ui.show(function()return c.state:get().root~=nil end,function()
        return c.button("Root chat",function()local id=c.state:peek().root if id then c.open(id) end end,"secondary")
    end),ui.show(function()return c.j().worker_notice~=nil end,function()
        return note(function()return c.j().worker_notice or "" end)
    end),
    todoList(c),group("Workers",true,false),group("Background tasks",false,false),
    group("Completed workers",true,true),group("Task history",false,true),
    ui.show(function()return c.j().local_owner and c.has("worker_budget_v1") and c.j().session_id~=nil end,function()
        return budget(c)
    end),
    ui.show(function()return c.has("todo_state") end,function()
        return c.button("Refresh task list",function()c.cmd("details",{panel="todos"})end)
    end))
end

return M
