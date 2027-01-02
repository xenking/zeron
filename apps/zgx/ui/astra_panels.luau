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
    return ui.column {w_full=true,gap="$zeron.space.snug",...}
end
local function row(...)
    return ui.row {w_full=true,gap="$space.1",items="center",flex_wrap=true,...}
end
local function each(get,build,key)
    return ui.each(ui.computed(get),build,{key=key,gap="$zeron.space.tight",w_full=true})
end
local function card(...)
    return ui.column {p="$space.3",w_full=true,gap="$space.2",rounded="$radius.lg",bg="$zeron.secondary.bg",...}
end
local function field(state,label,submit,id)
    -- TextField also commits on blur. Saving a profile must never dial it.
    return ds.TextField {value=state,placeholder=label,w_full=true,input_id=id,
        on_key=if submit then function(e)
            if e.key=="Enter" then submit() return true end
            return false
        end else nil}
end
local approvals=require("@app/screens/chat/approvals")
function M.decisions(c)
    return approvals.decisions(c)
end

local function disclosure(label, id, content)
    local expanded=ui.use_state(false)
    return column(ui.button {id=id, label=label, h=32, w_full=true, items="center", direction="row",
        gap="$space.2", cursor="pointer", rounded="$radius.md", hover={bg="$hover"},
        on_click=function()expanded:toggle()end,
        ds.Icon {name=function()return if expanded:get() then "alt-arrow-down" else "alt-arrow-right" end,size=14},
        ds.Text {label,style="body",grow=1}},
        ui.show(expanded,content))
end

local function hosts(c)
    local target,relays,id=ui.use_state(""),ui.use_state(""),ui.use_state("")
    local alias,name=ui.use_state(""),ui.use_state("")
    local function machines()return c.state:get().machine_list or {}end
    local function ssh(save)
        c.fire("ssh",{alias=alias:peek(),save=save})
    end
    local function iroh(save)
        c.fire("iroh",{name=name:peek(),target=target:peek(),relays=relays:peek(),save=save})
    end
    local function external()
        if id:peek()~="" then c.open(id:peek()) end
    end
    local function current()
        for _,m in ipairs(machines()) do if m.current then return m end end
        return {name=c.state:get().name, current=true}
    end
    local function otherHosts()
        local list={}
        for i,m in ipairs(machines()) do
            if not m.current then
                local entry=table.clone(m)
                entry.index=i
                table.insert(list,entry)
            end
        end
        return list
    end
    local function preference(get)
        return ui.show(function()return get().key~=nil end,function()
            return ui.show(function()return get().default end,function()
                return ui.row {gap="$space.1",items="center",shrink=0,
                    ds.Icon {name="check",size=14,color="$zeron.tone.accent.ink"},
                    ds.Text {"Default",style="caption",tone="secondary"}}
            end,function()
                return c.button("Set default",function()c.fire("default_host",{key=get().key})end)
            end)
        end)
    end
    local function status()
        local j=c.j()
        local text=j.status
        if j.online and (not text or text=="" or text=="Idle") then text="Connected" end
        if not text or text=="" then text="Offline" end
        local transport=(j.machine or {}).transport
        if transport and transport~="This Mac" and transport~="Local" and not string.find(c.state:get().name,transport,1,true) then
            return transport.." · "..text
        end
        return text
    end
    local function sharing()
        local state=(c.j().machine or {}).sharing
        if state=="ready" then return "Tabs & drafts · Synced" end
        if state=="full" then return "Tabs & drafts · Storage full" end
        if state=="unavailable" then return "Tabs & drafts · Reconnect" end
        return "Tabs & drafts · Connecting…"
    end
    local tab=ui.use_state("Machines")
    local function choose(label,key)
        return ui.button {id=key,label=label,h=26,px="$space.2",rounded="$radius.md",items="center",cursor="pointer",
            bg=function()return if tab:get()==label then "$zeron.secondary.bg" else "#00000000" end,
            hover={bg="$hover"},on_click=function()tab:set(if tab:peek()==label then "Machines" else label)end,
            ui.text {label,text_size="$font.size.sm",color=function()return if tab:get()==label then "$text.primary" else "$text.secondary" end}}
    end
    local function home()
        return column(card(
        ui.row {w_full=true,items="center",gap="$space.2",
            ds.Icon {name="remote-server",size=17,color="$zeron.tone.accent.ink"},
            ui.column {grow=1,min_w=0,title(function()return current().name end),line(status)},
            preference(current)},
        ui.show(function()return c.j().online end,function()
            return row(c.button("Reconnect",function()c.fire("reconnect")end,"secondary"),
                c.button("Disconnect",function()c.fire("disconnect")end))
        end,function()
            return row(c.button("Connect",function()c.fire("connect")end,"secondary"),
                ui.show(function()return c.j().can_start_jcode and c.j().status=="Offline"end,function()
                    return c.button("Start Jcode",function()c.fire("start_jcode")end,"primary","start-jcode")
                end))
        end),
        ui.show(function()return (c.j().machine or {}).sharing~=nil end,function()return line(sharing) end),
        ui.show(function()return (c.j().machine or {}).can_restore end,function()
            return ui.show(function()return (c.j().machine or {}).restoring end,function()
                return line("Reading Desktop tabs…")
            end,function()
                return row(c.button("Restore Desktop tabs",function()c.fire("restore_tabs")end,"secondary"))
            end)
        end),
        ui.show(function()return (c.j().machine or {}).note~=nil end,function()
            return line(function()return (c.j().machine or {}).note or ""end)
        end)),
        ui.show(function()return #otherHosts()>0 end,function()
            return column(title("Other machines"),each(otherHosts,function(machine,_,now)
                local function get()return now:get()end
                local function switch(copy)
                    local m=get()
                    c.fire("host",{index=m.index,key=m.key,copy_text=copy})
                end
                return ui.column {id="machine-"..machine.index,w_full=true,px="$space.1",py="$space.1",rounded="$radius.lg",hover={bg="$hover"},
                    ui.row {items="center",gap="$space.1",w_full=true,
                        ui.button {label=machine.name,h=30,grow=1,min_w=0,cursor="pointer",direction="row",items="center",
                            gap="$space.2",px="$space.1",on_click=function()switch(nil)end,
                            ds.Icon {name="remote-server",size=15,color="$text.secondary"},
                            ui.text {machine.name,literal=true,min_w=0,truncate=true,grow=1,text_size="$font.size.sm"}},
                        preference(get),
                        ui.show(function()return get().saved and not get().default and not get().in_use end,function()
                            return ds.IconButton {label="Forget profile",tooltip="Forget profile",icon="trash-bin-minimalistic",tone="quiet",size="sm",
                                on_click=function()c.fire("forget_host",{key=get().key})end}
                        end)},
                    ui.show(function()
                        local s=c.state:get()
                        return s.new_draft and s.draft.text~="" and not s.draft.uncertain
                    end,function()
                        return row(c.button("Copy draft here",function()switch(true)end,"ghost","copy-draft-"..machine.index))
                    end)}
            end,function(machine)return machine.key end))
        end),
        ui.show(function()return c.j().online and c.state:get().new_draft end,function()
            return column(title("Project"),field(c.cwd,"Absolute path on this host"),
                ui.show(function()return c.j().local_owner end,function()
                    return row(c.button("Browse…",function()c.fire("folder")end))
                end))
        end))
    end
    return column(
        row(choose("Machines","connection-machines"),choose("SSH","ssh-settings"),choose("Iroh","iroh-settings"),
            ui.show(function()return c.j().online end,function()return choose("Session ID","session-by-id")end)),
        ui.switch(tab,{
            SSH=function()
                return column(field(alias,"SSH alias or user@host",function()ssh(false)end,"ssh-alias"),
                    row(c.button("Connect with SSH",function()ssh(false)end,"secondary"),
                        c.button("Save profile",function()ssh(true)end)))
            end,
            Iroh=function()
                return column(field(name,"Name (optional)"),field(target,"Endpoint ID or ticket"),field(relays,"Relay URLs (optional)"),
                    row(c.button("Connect with Iroh",function()iroh(false)end,"secondary"),
                        c.button("Save profile",function()iroh(true)end)))
            end,
            ["Session ID"]=function()
                return column(field(id,"Session ID",external),row(c.button("Open session",external,"secondary")))
            end,
        },home))
end

local routes=require("@app/screens/chat/routes")
local Pastes=require("@app/screens/chat/pastes")
local Results=require("@app/screens/chat/results")
local function topics(c)
    return column(
        ui.show(function()return c.j().session_id~=nil and c.has("side_questions_v1") and not c.state:get().managed end,function()
            return column(row(c.button("New side question",function()c.cmd("fork_topic")end,"secondary","new-side-question"),
                c.button("Refresh",function()c.cmd("details",{panel="topics"})end)),
                each(function()return c.j().topics or {} end,function(item)
                    local owner=c.state:peek().token
                    return card(title(function()return c.j().topic_titles[item.session_id] or "Untitled side question" end),
                        row(c.button("View answer",function()
                            if c.state:peek().token==owner and c.j().session_id==item.parent_session_id then
                                c.cmd("side",{action="open",id=item.session_id})
                                c.show("")
                            end
                        end,"secondary"), c.button("Continue topic",function()
                            if c.state:peek().token==owner and c.j().session_id==item.parent_session_id then c.open(item.session_id) end
                        end,"ghost")))
                end,function(item)return c.state:get().token.."/"..item.session_id end))
        end,function()return line("Open a personal session on a server with side questions.")end))
end
local function results(c)
    local function memory(row) return string.sub(row.role,1,7)=="Memory " end
    local function anyMemory()
        for _, row in ipairs(c.j().rows) do if memory(row) then return true end end
        return false
    end
    return column(
        Pastes.previews(c,c.text,function()return c.state:get().draft.pastes end),
        ui.show(anyMemory,function()
            return c.button(function()return if c.state:get().reveal_memory then "Hide memory contents" else "Reveal memory in this chat" end,
                function()c.fire("memory_visibility",{visible=not c.state:peek().reveal_memory})end)
        end),
        ui.show(function()return c.j().earlier end,function()
            return c.button("Load earlier",function()c.cmd("earlier")end)
        end),
        Results.tasks(c),
        each(function()
            local rows, tasks={},{}
            for _,task in ipairs((c.j().background or {}).tasks or {}) do tasks[task.task_id]=true end
            local source=c.j().rows
            for i=#source,1,-1 do
                local r=source[i]
                local id,args=Results.job(r)
                local detail=r.detail or {}
                if id and tasks[id] and args.action=="status" and not args.command
                    and not (detail.failed or detail.error or (detail.tool or {}).is_error or r.turn_diff or r.result_ref)
                    and (r.text=="running" or r.text=="completed" or r.text=="queued") then continue end
                if r.role=="tool" or r.role=="assistant" or memory(r) or (r.detail or {}).ask then
                    table.insert(rows,{key=c.state:get().token.."/"..r.role.."/"..r.id,row=r})
                end
            end
            return rows
        end,function(item,_,current)
            local r=item.row
            local now=ui.computed(function()return current:get().row end)
            local owner=c.state:peek().token
            local function jump(kind)
                if c.state:peek().token~=owner then return end
                if require("@app/screens/chat/markers").reveal(owner,{row=r.id,kind=kind}) then c.show("") end
            end
            if memory(r) or (r.detail or {}).memory then
                return column(title(r.role),line(function()return now:get().text end),
                    row(c.button("Copy memory",function()
                        if c.state:peek().token==owner then ui.clipboard.write(now:peek().text) end
                    end)))
            end
            if r.role=="tool" then
                local info=ui.computed(function()
                    return Results.presentation(now:get(), (c.j().background or {}).tasks)
                end)
                return Results.header("index-"..r.id,info,function()jump("result")end,function()return false end)
            end
            return ui.row {w_full=true,items="center",gap="$space.1",min_w=0,
                ui.button {id="reply-index-"..r.id,label="Show message",min_w=0,grow=1,basis=0,
                    h=27,px="$space.1",bg="#00000000",hover={bg="$hover"},rounded="$radius.sm",
                    items="center",gap="$space.2",on_click=function()jump("message")end,
                    ds.Icon{name="chat-round-line",size=14,color="$text.secondary"},
                    ui.text {function()
                        local v=now:get()
                        if (v.detail or {}).ask then return "Answered question" end
                        return (string.gsub(v.text or "", "%s+", " "))
                    end,literal=true,min_w=0,truncate=true,text_size="$font.size.sm",color="$text.primary"}},
                ui.show(function()return now:get().turn_diff==true end,function()
                    return c.button("Turn diff",function()
                        c.show("Git")
                        c.fire("workspace",{action="turn_diff",value=r.id})
                    end)
                end)}
        end,function(item)return item.key end))
end


local function swarm(c)
    return approvals.swarm(c)
end

function M.view(c)
    return ui.column {grow=1,basis=0,gap="$space.2",min_h=0,w_full=true,
        ui.scroll {grow=1,basis=0,w_full=true,
            ui.switch(c.panel,{
                Hosts=function()return hosts(c)end, Cache=function()return routes.cache(c,formatted)end,
                Topics=function()return topics(c)end, Results=function()return results(c)end,
                Swarm=function()return swarm(c)end,Todos=function()return swarm(c)end,
                Queue=function()
                    if c.state:get().managed or c.j().read_only then
                        return line(function()
                            local n=#c.j().queue
                            if n==0 then return "No queued messages" end
                            return if n==1 then "1 queued message" else tostring(n).." queued messages"
                        end)
                    end
                    return column(ui.show(function()return c.j().rollout~=nil end,function()
                        return card(line(function()return c.j().rollout or ""end),
                            ui.show(function()return c.j().cancellable_rollout~=nil end,function()
                                local id=c.j().cancellable_rollout
                                return c.button("Cancel wait",function()c.cmd("cancel_rollout",{id=id})end)
                            end))
                    end),
                    ui.show(function()return c.j().unconfirmed_id~=nil end,function()
                        return card(line(function()
                            return if c.j().retry_ready then "Delivery unknown. Check the session before retrying." else "Waiting for the server to confirm the queued message."
                        end), row(
                            ui.show(function()return c.j().retry_ready and not c.j().rollout end,function()
                                return c.button("Retry same ID",function()c.cmd("retry_queue",{id=c.j().unconfirmed_id})end)
                            end),
                            ui.show(function()return c.has("queued_prompt_mutations_v1") end,function()
                                return c.button("Remove from queue",function()c.cmd("remove",{id=c.j().unconfirmed_id})end)
                            end)))
                    end),
                    ui.show(function()return c.j().running and c.has("force_stop_turn_v1") end,function()
                        local stop=ui.use_state("")
                        local function current()
                            local s=c.state:get()
                            return tostring(s.token).."/"..tostring(s.j.turn_epoch)
                        end
                        return row(c.button("Force stop…",function()stop:set(current())end,"danger"),
                            ui.show(function()return stop:get()==current() end,function()
                                return row(c.button("Cancel",function()stop:set("")end),
                                    c.button("Confirm force stop",function()
                                        local turn=c.j()
                                        if stop:peek()==current() and turn.running then
                                            c.cmd("stop",{turn_epoch=turn.turn_epoch})
                                        end
                                        stop:set("")
                                    end,"danger"))
                            end))
                    end),
                    row(c.button(function()return if c.state:get().draft.parked~="" then "Swap parked text" else "Park draft text" end,
                        function()c.fire("park")end),
                        ui.show(function()return #c.j().queue==0 end,function()return line("No queued messages")end)))
                end,
            },function()
                return line(function()
                    return if not c.j().session_id then "Open a session to use this action."
                        else "This action isn't available in this session."
                end)
            end)
        },
    }
end
return M
