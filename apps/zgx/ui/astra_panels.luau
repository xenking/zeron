local ds=require("@ds")
local M={}
local function line(s)
    return ds.Text {s,style="caption",tone="secondary",wrap=true,w_full=true,selectable=true}
end
local function title(s)
    return ds.Text {s,style="body",weight="$font.weight.semibold",wrap=true,w_full=true}
end
local function formatted(value,level)
    if type(value)~="table" then return tostring(value or "—") end
    local lines={}
    local keys={}
    for k in pairs(value) do table.insert(keys,k) end
    table.sort(keys,function(a,b)return tostring(a)<tostring(b)end)
    for _,key in ipairs(keys) do
        local v=value[key]
        local label=string.gsub(tostring(key),"_"," ")
        if type(v)=="table" and level<6 then
            table.insert(lines,string.rep("  ",level)..label.."\n"..formatted(v,level+1))
        elseif type(v)~="table" then
            table.insert(lines,string.rep("  ",level)..label.."    "..tostring(v))
        end
    end
    return table.concat(lines,"\n")
end
local function column(...)
    return ui.column {w_full=true,gap=10,...}
end
local function row(...)
    return ui.row {w_full=true,gap=4,items="center",flex_wrap=true,...}
end
local function each(get,build,key)
    return ui.each(ui.computed(get),build,{key=key,gap=6,w_full=true})
end
local function card(...)
    return ui.column {p=10,w_full=true,gap=6,rounded=8,bg="$background",...}
end
local function field(state,label,submit)
    return ds.TextField {value=state,placeholder=label,w_full=true,on_commit=submit}
end
local Decision=ui.component(function(p)
    local c,d=p.c,p.d
    local comment=ui.use_state("")
    local function vote(choice)
        c.cmd("answer",{id=d.id,revision=d.revision,choice=choice,comment=comment:peek()})
    end
    local options={}
    local direct=#d.choices>0 and not (d.questions[1] and (d.questions[1].multi_select or d.questions[1].allow_other))
    if not d.blocked then
        if direct then
            for i,v in ipairs(d.choices) do table.insert(options,c.button(v,function()vote(v)end,"secondary","choice-"..i)) end
        else
            local answers={}
            for i,q in ipairs(d.questions) do
                local chosen=ui.use_state({})
                local other=ui.use_state("")
                local notes={}

                table.insert(options,line(q.question))
                for _,opt in ipairs(q.options) do
                    local label=opt.label
                    local note=ui.use_state("")
                    notes[label]=note
                    table.insert(options,c.button(function()return (if table.find(chosen:get(),label) then "✓ " else "")..label end,function()
                        local list=if q.multi_select then table.clone(chosen:peek()) else {}
                        local idx=table.find(list,label)
                        if idx then table.remove(list,idx) else table.insert(list,label) end
                        chosen:set(list)
                    end,"secondary"))
                    table.insert(options,ui.show(function()return table.find(chosen:get(),label)~=nil end,
                        function()return field(note,"Comment on "..label)end))
                end
                if q.allow_other then table.insert(options,field(other,"Other answer")) end
                answers[i]=function()
                    local answer={}
                    if #chosen:peek()>0 then
                        answer.selected=chosen:peek()
                        local comments={}
                        for _,label in ipairs(answer.selected) do
                            local value=notes[label]:peek()
                            if value~="" then comments[label]=value end
                        end
                        if next(comments) then answer.comments=comments end
                    end
                    if other:peek()~="" then answer.other=other:peek() end
                    return answer
                end
            end
            table.insert(options,c.button("Submit answers",function()
                local forms={}
                for i,get in ipairs(answers) do forms[i]=get() end
                c.cmd("form",{id=d.id,revision=d.revision,answers=forms})
            end,"accent"))
        end
        if d.kind~="routing" then
            table.insert(options,c.button("Decline",function()c.cmd("decline",{id=d.id,revision=d.revision})end))
        end
    end
    return card(title((d.requester or "Jcode").." · "..d.kind),line(d.title),
        ui.show(function()return direct and not d.blocked and d.kind~="routing" end,function()
            return column(field(comment,"Comment"),ui.show(function()return c.j().transcript~=nil end,
                c.button("Use dictation for comment",function()
                    comment:set(c.j().transcript or "") c.cmd("dismiss_transcript")
                end)))
        end),row(table.unpack(options)))
end)
function M.decisions(c)
    return ui.show(function()return #c.j().decisions>0 end,function()
        return ui.scroll {max_h=190,w_full=true,
            each(function()return c.j().decisions end,function(d)return Decision {d=d,c=c}end,
                function(d)return c.state:get().token..d.id.."/"..d.revision..tostring(d.blocked)end)}
    end)
end

local function hosts(c)
    local target=ui.state("target","")
    local relays=ui.state("relays","")
    local id=ui.state("external","")
    local function external() c.open(id:peek()) end
    return column(title("Jcode hosts"),each(function()return c.state:get().hosts end,function(name,index)
        return c.button(name,function()c.fire("host",{index=index})end,"secondary")
    end),line(function()return c.state:get().name.." · "..(c.j().revision or c.j().status or "")end),
    row(c.button("Reconnect",function()c.fire("connect")end,"secondary"),c.button("Disconnect",function()c.fire("disconnect")end)),
    title("Project path on this host"),field(c.cwd,"Absolute path"),c.button("Browse on this Mac",function()c.fire("folder")end),
    title("Open existing session"),field(id,"Session ID",external),c.button("Open session",external,"secondary"),
    title("Iroh"),line("Use the Jcode device identity and pairing permissions. Leave relays blank for the Jcode default."),
    field(target,"Endpoint ID or ticket"),field(relays,"HTTPS relay URLs separated by spaces"),
    c.button("Connect with Iroh",function()
        c.fire("iroh",{target=target:peek(),relays=relays:peek()}) target:set("")
    end,"accent"),
    title("Capabilities"),line(function()return table.concat(c.j().capabilities,", ")end))
end

local function models(c)
    local q=ui.state("models.search","")
    local provider=ui.state("models.provider","")
    local function sources()
        local keys={"All"}
        for _,r in ipairs(c.j().routes) do
            if not table.find(keys,r.provider) then table.insert(keys,r.provider) end
        end
        return keys
    end
    local function choices()
        local rows={}
        local needle=string.lower(q:get())
        local filter=provider:get()
        local routes=c.j().routes
        if #routes==0 then
            for _,m in ipairs(c.j().models) do
                if string.find(string.lower(m),needle,1,true) then table.insert(rows,{model=m,available=true}) end
            end
        end
        for _,r in ipairs(routes) do
            if (filter=="" or filter=="All" or r.provider==filter) and string.find(string.lower(r.model),needle,1,true) then table.insert(rows,r) end
        end
        return rows
    end
    return column(title(function()return (c.j().model or "No model selected").." · "..(c.j().account or c.j().provider or "Automatic") end),
    ui.show(function()return c.j().pending_model~=nil end,function()
        return row(line(function()return "Pending for next turn · "..(c.j().pending_model or "")end),
            c.button("Cancel switch",function()c.cmd("cancel_model")end))
    end),
    row(c.button("Quota",function()c.show("Usage")end),c.button("Routing",function()c.show("Routing")end),
        c.button("Auto account",function()c.cmd("route",{})end)),
    field(q,"Find a model"),
    ui.row {gap=8,w_full=true,items="start",
        ui.column {w=114,gap=4,each(sources,function(name)
            return c.button(name,function()provider:set(name)end,"secondary")
        end,function(name)return name end)},
        ui.column {grow=1,basis=0,min_w=0,each(choices,function(r)
            return card(ds.Button {r.model,size="sm",tone="secondary",disabled=not r.available,on_click=function()c.cmd("set_model",{model=r.model})end},
                line((r.account or r.provider or "").." "..(r.detail or "")),
                ui.show(function()return r.account~=nil end,function()
                    return c.button("Use account",function()c.cmd("route",{account=r.account})end)
                end),
                ui.show(function()return c.j().model==r.model and c.j().provider==r.provider end,function()
                    return column(title("Effort"),each(function()return r.reasoning_efforts or {}end,function(e)
                        return c.button(e,function()c.cmd("effort",{effort=e})end,"secondary")
                    end),title("Speed"),each(function()return c.j().speed_options end,function(v)
                        return c.button(v.label or tostring(v.mode),function()c.cmd("speed",{mode=v.mode})end)
                    end))
                end))
        end,function(r)return r.model.."/"..(r.provider or "").."/"..(r.account or "")..tostring(r.available)end)},
    })
end

local QueueItem=ui.component(function(p)
    local c,item=p.c,p.item
    local body=ui.use_state(item.text)
    local function action(kind,args)
        local a=args or {}
        a.id=item.id c.cmd(kind,a)
    end
    local function move(up)
        local ids={}
        for i,v in ipairs(c.j().queue) do ids[i]=v.id end
        local i=table.find(ids,item.id)
        if not i then return end
        local n=i+(if up then -1 else 1)
        if ids[n] then ids[i],ids[n]=ids[n],ids[i] c.cmd("reorder",{ids=ids}) end
    end
    return card(title(item.mode.." · "..item.attachments.." attachments"),line(item.skill or ""),
        ds.TextArea {value=body,rows=2,max_rows=6,w_full=true},
        row(c.button("Save",function()action("edit",{text=body:peek()})end,"secondary"),
            c.button(if item.editing then "Resume" else "Hold",function()action("hold",{editing=not item.editing})end),
            c.button("Send now",function()action("interrupt")end),c.button("↑",function()move(true)end),c.button("↓",function()move(false)end)),
        row(c.button("Steer",function()action("mode",{mode="steer"})end),c.button("Delay",function()action("mode",{mode="after_yield"})end),
            c.button("Remove",function()action("remove")end,"danger")))
end)

local function results(c)
    return column(row(
        ui.show(function()return c.j().earlier end,function()
            return c.button("Load earlier",function()c.cmd("earlier")end)
        end),
        ui.show(function()return c.has("clean_history_v1") and c.has("bounded_history_v1") end,function()
            return c.button(function()return if c.j().clean then "Full history" else "Clean Chat" end,
                function()c.cmd("clean",{enabled=not c.j().clean})end)
        end)),title("Turn results"),
        each(function()
            local rows={}
            for _,r in ipairs(c.j().rows) do
                if r.detail or r.role=="tool" or r.role=="assistant" then table.insert(rows,r) end
            end
            return rows
        end,function(r,_,now)
            return card(title(r.role),line(function()return now:get().text end),
                ui.show(function()return now:get().detail~=nil end,function()
                    return line(function()return formatted(now:get().detail,0)end)
                end),
                c.button("Turn diff",function()
                    c.show("Git")
                    c.fire("workspace",{action="turn_diff",value=r.id})
                end,"secondary"))
        end,function(r)return r.id end))
end

local colors={"#8B82D4","#398EAF","#46A17D","#CA954B","#D26C83","#5985D5","#BB74B4","#919399"}
local function buckets(rows,total)
    local out,sum={},0
    for i,b in ipairs(rows or {}) do
        if type(b.tokens)=="number" and b.tokens>0 then
            local label=string.gsub(b.kind or b.name or "other","_"," ")
            table.insert(out,{name=label,tokens=b.tokens,color=colors[1+(i-1)%7]})
            sum+=b.tokens
        end
    end
    if total and total>sum then table.insert(out,{name="Other",tokens=total-sum,color=colors[8]}) end
    return out
end

local function meter(get)
    local parts=ui.computed(get)
    local key=function(r)return r.name.."/"..r.tokens..r.color end
    return column(ui.row {h=8,w_full=true,gap=1,rounded=4,
        ui.each(parts,function(r)
            return ui.div {h=8,basis=0,grow=r.tokens,bg=r.color}
        end,{key=key,direction="row"})},
        ui.each(parts,function(r)
            return ui.row {gap=8,items="center",w_full=true,
                ui.div {w=10,h=10,rounded=3,bg=r.color},
                ds.Text {r.name,grow=1,truncate=true},ds.Text {tostring(r.tokens),style="caption"}}
        end,{key=key,gap=4,w_full=true}))
end

local function context(c)
    local threshold=ui.state("threshold","")
    return column(title(function()return tostring(c.j().prompt_tokens or "—").." / "..tostring(c.j().budget or "—").." tokens"end),
        ui.show(function()local d=c.j().details return type(d)=="table" and d.categories~=nil end,function()
            return card(line(function()
                local d=c.j().details or {}
                local m=d.meter or {}
                return (if d.estimated then "Estimated" else "Reported").." · "..(m.route or d.model or "Current session")
            end),meter(function()local d=c.j().details or {} return buckets(d.categories,d.total_tokens)end),
            ui.show(function()local d=c.j().details or {} return d.conversation~=nil end,function()
                return column(title("Conversation"),meter(function()
                    local conv=(c.j().details or {}).conversation or {}
                    return buckets(conv.parts,conv.total_tokens)
                end))
            end),
            line(function()
                local forecast=(c.j().details or {}).action_forecast or {}
                local measurement=forecast.compact_measurement
                if not measurement then return "No measured compaction yet" end
                local before,after=measurement.before_tokens,measurement.after_tokens
                local delta=after-before
                return "Last compaction   "..before.." → "..after.."   ("..(if delta>0 then "+" else "")..delta.." tokens)"
            end))
        end),
        row(c.button("Remeasure",function()c.cmd("details",{panel="context"})end),c.button("Compact now",function()c.cmd("compact")end,"secondary"),
            c.button("Preview Shake Tools",function()c.cmd("shake",{})end)),
        ui.show(function()local d=c.j().details return type(d)=="table" and type(d.confirmation)=="string" end,function()
            return c.button("Apply cleanup",function()c.cmd("shake",{confirmation=c.j().details.confirmation})end,"secondary")
        end),
        field(threshold,"Compaction threshold in tokens"),
        c.button("Apply threshold",function()local n=tonumber(threshold:peek()) if n then c.cmd("threshold",{tokens=n}) end end),
        line(function()
            local d=c.j().details or {}
            if d.categories then return formatted({budget=d.meter,forecast=d.action_forecast,tools=d.on_demand_tools},0) end
            return formatted(d,0)
        end))
end

local function skills(c)
    return column(row(c.button("For one prompt",function()c.pinned:set(false)end),
        c.button("Pin",function()c.pinned:set(true)end),c.button("Clear",function()c.skill:set("") c.pinned:set(false)end)),
        line(function()return if c.pinned:get() then "Pinned for this draft and session" else "Next prompt only"end),
        each(function()return c.j().skills end,function(r)
            local name=if type(r)=="string" then r else r.name or r.id or ""
            return card(c.button(name,function()
                c.skill:set(name)
                if string.match(c.text:peek(),"^/[^%s]*$") then c.text:set("") end
                c.show("")
            end,"secondary"),line(if type(r)=="table" then r.description or "" else ""))
        end,function(r)return if type(r)=="string" then r else r.name or r.id end))
end

local function swarm(c)
    local calls=ui.state("worker.calls","")
    local seconds=ui.state("worker.seconds","")
    local function group(name,worker,finished)
        local expanded=ui.state("expand."..name,not finished)
        local function items()
            local rows={}
            local src=if worker then c.j().workers else (c.j().background or {}).tasks or {}
            for _,v in ipairs(src) do
                local status=string.lower(v.status or "")
                local ended=table.find({"completed","stopped","superseded","interrupted","failed","finished","cancelled","done","closed"},status)~=nil
                if ended==finished and (not worker or v.session_id~=c.j().session_id) then table.insert(rows,v) end
            end
            return rows
        end
        return ui.show(function()return #items()>0 end,function()
            return column(c.button(function()return (if expanded:get() then "⌄  " else "›  ")..name.."   "..#items()end,
                function()expanded:set(not expanded:peek())end,"secondary"),
                ui.show(function()return expanded:get()end,function()
                    return each(items,function(w,_,now)
                        local link=if worker then c.button(w.agent_label or w.session_id,function()c.open(w.session_id)end,"secondary")
                            else title(w.label or w.task_id)
                        return card(link,line(function()return formatted(now:get(),0)end))
                    end,function(w)return w.task_id or w.session_id end)
                end))
        end)
    end
    return column(ui.show(function()return c.state:get().root~=nil end,function()
        return c.button("Root chat",function()local id=c.state:peek().root if id then c.open(id) end end,"secondary")
    end),group("Workers",true,false),group("Background tasks",false,false),
        group("Completed workers",true,true),group("Task history",false,true),
        ui.show(function()return c.has("worker_budget_v1")end,function()
            return column(field(calls,"Extra calls"),field(seconds,"Extra seconds"),
                c.button("Extend worker limit",function()
                    c.cmd("extend_worker",{calls=tonumber(calls:peek()) or 0,seconds=tonumber(seconds:peek()) or 0})
                end))
        end),line(function()return formatted(c.j().details,0)end))
end

function M.view(c)
    local links={}
    for _,v in ipairs({"Models","Context","Routing","Usage","Cache","Tools","Skills","Mode","Swarm","Todos","Topics","Results"}) do
        table.insert(links,c.button(v,function()c.show(v)end))
    end
    return ui.column {grow=1,basis=0,gap=8,min_h=0,w_full=true,
        row(table.unpack(links)),
        ui.scroll {grow=1,basis=0,w_full=true,
            ui.switch(c.panel,{
                Hosts=function()return hosts(c)end, Models=function()return models(c)end,
                Context=function()return context(c)end,Results=function()return results(c)end,
                Swarm=function()return swarm(c)end,Skills=function()return skills(c)end,
                Queue=function()
                    return column(ui.show(function()return c.j().rollout~=nil end,function()
                        return card(line(function()return c.j().rollout or ""end),
                            c.button("Cancel wait",function()c.cmd("cancel_rollout")end))
                    end),
                    ui.show(function()return c.j().retry_ready and c.j().unconfirmed_id~=nil end,function()
                        return card(line("Delivery unknown. Check the session before retrying."),
                            row(c.button("Retry same ID",function()c.cmd("retry_queue",{id=c.j().unconfirmed_id})end),
                                c.button("Remove from queue",function()c.cmd("remove",{id=c.j().unconfirmed_id})end)))
                    end),
                    ui.show(function()return c.j().running and c.has("force_stop_turn_v1") and not c.state:get().managed end,function()
                        -- Scope confirmation to this running turn. Disposing the
                        -- running branch clears it even when the host is reused.
                        local stop=ui.use_state("")
                        return row(c.button("Force stop…",function()stop:set(c.state:peek().token)end,"danger"),
                            ui.show(function()return stop:get()==c.state:get().token end,function()
                                return row(c.button("Cancel",function()stop:set("")end),
                                    c.button("Confirm force stop",function()
                                        if stop:peek()==c.state:peek().token and c.j().running then c.cmd("stop") end
                                        stop:set("")
                                    end,"danger"))
                            end))
                    end),
                    c.button(function()return if c.state:get().draft.parked~="" then "Swap parked text" else "Park draft text" end,
                        function()c.fire("park")end),
                    c.button(function()return "Next message  ·  "..c.mode:get()end,function()
                        c.mode:set(({send="queue",queue="steer",steer="after_yield",after_yield="send"})[c.mode:peek()] or "send")
                    end,"secondary"),line(function()return if #c.j().queue==0 then "No queued messages" else "Server queue" end),
                        each(function()return c.j().queue end,function(item)return QueueItem {c=c,item=item}end,
                            function(r)return r.id..r.mode..tostring(r.editing)..r.text end))
                end,
            },function()
                return column(title(function()return c.panel:get()end),line(function()return formatted(c.j().details,0)end))
            end)
        },
    }
end
return M
