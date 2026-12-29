-- Only an attached session's descendants belong in its worker list. The
-- catalog keeps the parent chain even when a coordinator has stopped.
local ds = require("@ds")
local Menu = require("@ds/menu")
local roles = require("@app/screens/shell/roles")
local state = ui.shared("astra", {})
local M = {}
local ended = {completed=true, stopped=true, superseded=true, interrupted=true, failed=true,
    finished=true, cancelled=true, done=true, closed=true, ready=true, crashed=true}

local function grant_text(grant)
    if not grant then return nil end
    local values, modes = {}, {}
    for _,mode in ipairs(grant.modes or {}) do table.insert(modes,"/"..mode) end
    if #modes>0 then table.insert(values,table.concat(modes,", ")) end
    if grant.profile then table.insert(values,grant.profile) end
    local spawn = grant.spawn or {}
    if (spawn.max_agents or 0)>0 and (spawn.depth or 0)>0 then
        table.insert(values,spawn.max_agents.." agents")
        table.insert(values,"depth "..spawn.depth)
    else
        table.insert(values,"No spawn")
    end
    local limits = grant.limits or {}
    if limits.tool_calls then table.insert(values,limits.tool_calls.." calls") end
    if limits.runtime_secs then table.insert(values,limits.runtime_secs.."s") end
    return table.concat(values," · ")
end

function M.members(j,s)
    local root=j.session_id
    if not root then return {} end
    local by, children, label = {}, {}, root
    local topics,requests={},{}
    for _,topic in ipairs(j.topics or {}) do topics[topic.session_id]=true end
    if j.side and j.side.id then topics[j.side.id]=true end
    for _,card in ipairs(j.decisions or {}) do
        if card.owner then requests[card.owner]=true end
    end
    for _,r in ipairs(j.catalog or {}) do
        if r.id==root then
            label=r.title or root
        elseif r.parent_id and not topics[r.id] then
            by[r.id]={session_id=r.id, agent_label=r.agent_label, title=r.title,
                status=r.swarm_status or r.status, parent_session_id=r.parent_id,
                worker=r.worker, spawn_grant=r.spawn_grant, working_dir=r.working_dir}
        end
    end
    for _,source in ipairs(j.workers or {}) do
        -- Older swarm snapshots can include peers without report-back data.
        -- Only an explicit parent (live or catalogued) links them to this chat.
        if source.session_id~=root and not topics[source.session_id]
            and (source.parent_session_id or by[source.session_id]) then
            local row=by[source.session_id] or {}
            for k,v in pairs(source) do row[k]=v end
            by[source.session_id]=row
        end
    end
    for id,row in pairs(by) do
        local parent=row.parent_session_id
        if not parent or parent=="" or parent==id then continue end
        local supplied=row.agent_label
        if not supplied or supplied=="" then row.agent_label=row.title or id end
        if s then
            local seat=(s.seat_by_session or {})[id]
            local status=string.lower(row.status or "")
            local activity=string.lower((seat and seat.status) or "")
            row.needs=requests[id] or roles.needs_reply(status) or roles.needs_reply(activity)
            row.busy=roles.working(status) or roles.working(activity)
            local title=if row.title and row.title~="" and row.title~=id then row.title else row.agent_label
            row.title=if title==id and seat then seat.seat else title
            row.role=roles.for_session(s,id,supplied,parent,row.title)
        end
        children[parent]=children[parent] or {}
        table.insert(children[parent],row)
    end
    local out={}
    local function walk(id,depth,path)
        if not children[id] then return false end
        table.sort(children[id],function(a,b)
            if a.needs~=b.needs then return a.needs==true end
            if a.agent_label==b.agent_label then return a.session_id<b.session_id end
            return a.agent_label<b.agent_label
        end)
        local active=false
        for _,row in ipairs(children[id]) do
            row.path=path.." › "..row.agent_label
            row.depth=depth
            row.grant=grant_text(row.spawn_grant)
            table.insert(out,row)
            local nested=walk(row.session_id,depth+1,row.path)
            row.done=not row.needs and not row.busy and ended[string.lower(row.status or "")]==true
            row.finished=row.done and not nested
            if not row.finished then active=true end
        end
        return active
    end
    walk(root,1,label)
    return out
end

local function title_of(s)
    for _,r in ipairs(s.j.catalog or {}) do
        if r.id==s.j.session_id then return r.title or r.agent_label or r.id end
    end
    return s.j.session_id or ""
end

local function status(row)
    if row.needs then return "Needs you","status-input" end
    if row.busy then return "Working","status-working" end
    local value=string.lower(row.status or "")
    if value=="failed" or value=="crashed" then return "Failed","status-failed" end
    if row.done then return "Finished","status-done" end
    value=string.gsub(row.status or "","_"," ")
    return string.upper(string.sub(value,1,1))..string.sub(value,2),nil
end

-- Only ask the existing, read-only receipt reader about this turn. A new
-- prompt must not inherit a diff from the answer still visible above it.
local function turn_action(owner)
    local function target()
        local s=state:get()
        local j,w=s.j,s.workspace
        if s.token~=owner or s.managed or not j or not j.online or j.read_only or j.running
            or not j.session_id or not w or w.session~=j.session_id then return nil end
        local answer,tool
        for i=#j.rows,1,-1 do
            local row=j.rows[i]
            if row.role=="user" or string.match(row.role,"^Automation ") or string.match(row.role,"^Agent ") then
                return if answer then tool else nil
            end
            if row.role=="assistant" then answer=true end
            if answer and not tool and row.role=="tool" then
                local detail=row.detail or {}
                local name=(detail.tool or {}).name or detail.name
                if name=="edit" or name=="write" or name=="apply_patch" then tool=row.id end
            end
        end
        return nil
    end
    return ui.presence(target,function(id)
        local recorded=ui.call_sync("jcode.turn_diff",{token=owner,id=id})
        if not recorded or not recorded.diff or recorded.diff=="" then return ui.div {} end
        local requested=ui.use_state(nil)
        -- Wait for the historical comparison before mounting Git. Otherwise
        -- the workspace would refresh the live checkout on its first open.
        ui.effect(function()
            local revision=requested:get()
            if not revision then return end
            local w=state:get().workspace
            if target()==id and w.historical and w.comparison_revision~=revision then
                requested:set(nil)
                require("@app/screens/shell/jcode").show("Git")
            end
        end)
        return ds.Button {id="reply-turn-diff",label="Turn diff",size="xs",tone="ghost",gap="$space.1",
            on_click=function()
                if target()~=id then return end
                local w=state:peek().workspace
                requested:set(w.comparison_revision)
                ui.invoke("astra",{op="workspace",token=owner,arg={action="turn_diff",value=id,root=w.cwd}})
            end,
            ds.Icon {name="file-diff",size=14,color="$text.secondary"},
            ui.text {"Turn diff",text_size="$font.size.sm",color="$text.secondary"}}
    end)
end

function M.actions(owner)
    local roster=ui.computed(function()
        local s=state:get()
        if s.token~=owner or not s.j or not s.j.online or s.managed or s.j.read_only then return {} end
        return M.members(s.j,s)
    end)
    local agents=ui.show(function()return #roster:get()>0 end,function()
        local showing=ui.use_state(false)
        local expanded=ui.use_state(false)
        local permissions=ui.use_state(false)
        local function count(key)
            local n=0
            for _,row in ipairs(roster:get()) do if row[key] then n+=1 end end
            return n
        end
        local function agents()
            local n=#roster:get()
            return if n==1 then "1 agent" else n.." agents"
        end
        local function needs()
            local n=count("needs")
            return if n==1 then "1 needs you" else n.." need you"
        end
        local function rows(done)
            return ui.each(ui.computed(function()
                local entries={}
                for _,r in ipairs(roster:get()) do
                    if r.finished==done then table.insert(entries,r) end
                end
                return entries
            end),function(item,_,now)
                local id=item.session_id
                local line,icon=status(item)
                local role=item.role
                local detail=if line=="" then role.name else role.name.." · "..line
                return ui.column {w_full=true,pl=function()return math.min(now:get().depth-1,5)*14 end,
                    Menu.Row {id="status-worker-"..id,label=item.title,role="button",
                        lead=Menu.glyph(role.icon,role.color),description=detail,
                        on_click=function()
                            if state:peek().token~=owner then return end
                            for _,r in ipairs(roster:peek()) do
                                if r.session_id==id then
                                    showing:set(false)
                                    ui.invoke("astra",{op="open",token=owner,arg={id=id}})
                                    return
                                end
                            end
                        end,
                        trail=if icon then {ds.Icon {name=icon,size=14,color="$text.secondary"}} else nil},
                    if item.grant then ui.show(permissions,function()
                        return ds.Text {item.grant,literal=true,style="caption",tone="secondary",
                            px="$space.2",pb="$space.1",w_full=true,wrap=true}
                    end) else nil}
            end,{w_full=true,key=function(r)
                return table.concat({r.session_id,r.title,r.role.name,r.role.color,status(r),r.grant or ""},"/")
            end})
        end
        return ui.popover(Menu.panel {
            open=showing,placement={side="top",align="start",offset=6},w=324,
            anchor=ds.Button {id="swarm-status",size="xs",tone="ghost",gap="$space.1",
                label=function()return agents()..(if count("needs")>0 then " · "..needs() else "")end,
                on_click=function()showing:toggle()end,
                ds.Icon {name="users-group-rounded",size=14,color="$text.secondary"},
                ui.text {agents,text_size="$font.size.sm",color="$text.secondary"},
                ui.show(function()return count("needs")>0 end,function()
                    return ui.row {gap="$space.1",items="center",
                        ds.Icon {name="status-input",size=13,color="$warning"},
                        ui.text {needs,text_size="$font.size.sm",color="$warning"}}
                end)},
            build=function()
                return ui.column {w_full=true,p="$space.1",
                    ui.row {w_full=true,px="$space.2",py="$space.1",gap="$space.2",items="center",
                        ui.column {grow=1,min_w=0,
                            ds.Text {"Linked work",style="body",weight="$font.weight.semibold"},
                            ui.text {function()return title_of(state:get())end,truncate=true,literal=true,
                                text_size="$font.size.xs",color="$text.tertiary"}},
                        ui.show(function()return count("grant")>0 end,function()
                            return ds.IconButton {id="agent-permissions",icon="shield-check",label="Agent permissions",
                                tooltip="Agent permissions",tone="quiet",size="sm",on_click=function()permissions:toggle()end}
                        end),
                        ds.IconButton {icon="close",label="Close linked work",tone="quiet",size="sm",
                            on_click=function()showing:set(false)end}},
                    ui.scroll {w_full=true,max_h=300,
                        ui.column {w_full=true,rows(false),
                            ui.show(function()return count("finished")>0 end,function()
                                return ui.column {w_full=true,
                                    ds.Button {id="finished-workers",size="sm",tone="ghost",
                                        function()return (if expanded:get() then "⌄  " else "›  ").."Finished · "..count("finished") end,
                                        on_click=function()expanded:toggle()end},
                                    ui.show(expanded,function()return rows(true)end)}
                            end)}},
                    ui.div {h=1,w_full=true,my="$space.1",bg="$border"},
                    Menu.Row {id="linked-work-openrig",icon="checklist",label="OpenRig Work",role="button",
                        description="Filter by owner or state",trail={ds.Icon {name="alt-arrow-right",size=14,color="$text.secondary"}},
                        on_click=function()
                            if state:peek().token~=owner or #roster:peek()==0 then return end
                            showing:set(false)
                            require("@app/screens/shell/jcode").work()
                        end}}
            end})
    end)
    return ui.row {items="center",gap="$space.1",agents,turn_action(owner)}
end

-- The host supplies a return tab for managed work. An ordinary worker
-- (including promoted side questions) follows its actual session ancestry.
local function back_target(s)
    local j=s.j
    if not j or not j.online or not j.session_id then return end
    if s.return_tab then return "tab",s.return_tab.id,s.return_tab.title end
    local parent=s.root
    for _,r in ipairs(j.catalog or {}) do
        if r.id==j.session_id and r.parent_id and r.parent_id~="" and r.parent_id~=j.session_id then
            parent=r.parent_id
            break
        end
    end
    if not parent or parent==j.session_id then return end
    for _,r in ipairs(j.catalog or {}) do
        if r.id==parent then return "open",parent,r.title or r.agent_label or parent end
    end
    if s.root then return "open",s.root,"Back to chat" end
end

-- At depth two or greater, keep both destinations in the same breadcrumb.
local function root_target(s)
    local op,parent=back_target(s)
    if op~="open" or not s.root or s.root==parent then return end
    for _,r in ipairs(s.j.catalog or {}) do
        if r.id==s.root then return s.root,r.title or r.agent_label or s.root end
    end
    return s.root,"Root chat"
end

function M.back()
    return ui.presence(function()
        local s=state:get()
        local op,id=back_target(s)
        return if id then s.token.."/"..op.."/"..id else nil
    end,function(key)
        local function title()
            local _,_,label=back_target(state:get())
            return label or "Back to chat"
        end
        local function deep() return root_target(state:get())~=nil end
        return ui.column {w_full=true,min_w=0,shrink=0,
            ui.row {w_full=true,px="$space.2",h=36,items="center",gap="$space.2",
                ui.presence(function()return root_target(state:get())end,function(root)
                    local function name()
                        local _,label=root_target(state:get())
                        return label or "Root chat"
                    end
                    return ui.button {id="side-root",label=name,tooltip="Back to root chat",h=26,px="$space.1",py=0,
                        min_w=0,items="center",gap="$space.1",rounded="$radius.sm",bg="#00000000",hover={bg="$hover"},
                        on_click=function()
                            local s=state:peek()
                            local op,id=back_target(s)
                            if id and s.token.."/"..op.."/"..id==key and root_target(s)==root then
                                ui.invoke("astra",{token=s.token,op="open",arg={id=root}})
                            end
                        end,
                        ds.Icon {name="arrow-left",size=14,color="$text.secondary"},
                        ui.text {name,literal=true,min_w=0,truncate=true,text_size="$font.size.sm",color="$text.secondary"}}
                end),
                ui.button {id="side-back",label=title,h=26,px="$space.1",py=0,
                    min_w=0,items="center",gap="$space.1",rounded="$radius.sm",bg="#00000000",hover={bg="$hover"},
                    on_click=function()
                        local s=state:peek()
                        local op,id=back_target(s)
                        if id and s.token.."/"..op.."/"..id==key then
                            ui.invoke("astra",{token=s.token,op=op,arg={id=id}})
                        end
                    end,
                    ds.Icon {name=function()return if deep() then "alt-arrow-right" else "arrow-left" end,size=14,color="$text.secondary"},
                    ui.text {title,literal=true,min_w=0,truncate=true,text_size="$font.size.sm",color="$text.secondary"}},
                ui.div {grow=1,min_w=0},
                ui.show(function()return state:get().managed==true end,function()
                    return ds.Button { "Workflow trace", id="hud-workflow", size="xs", tone="ghost",
                        on_click=function()require("@app/screens/chat/trace/view").workflow()end }
                end)},
            ui.div {h=1,w_full=true,bg="$zeron.inset.edge"}}
    end)
end
return M
