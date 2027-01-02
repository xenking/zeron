-- Bind the Zeron shell's session sources to the selected Jcode connection.
local ds = require("@ds")
local sessions = require("@account/sessions")
local route = require("@app/screens/shell/route")
local roles = require("@app/screens/shell/roles")
local routes = require("@app/screens/chat/routes")
local state = ui.shared("astra", {})
local panel = ui.shared("astra.panel", "")
local view = require("@app/screens/shell/view")
local M = {}
local chat = require("@app/screens/chat/jcode")
local panels = require("@app/astra_panels")
local workspace = require("@app/astra_workspace")
local preview = require("@app/screens/chat/media_preview")

local function fire(op, arg)
    ui.invoke("astra", {op=op, arg=arg or {}, token=state:peek().token})
end
local function cmd(kind, arg)
    local a = arg or {}
    a.kind = kind
    fire("command", a)
end
local places = require("@app/screens/rig")
local sectionRequested=false
local function showRig(section)
    places.close()
    sectionRequested=panel:peek()~="OpenRig"
    fire("rig",{action="show",value=section})
    panel:set("OpenRig")
end
local function show(name)
    if name=="Mail" then places.go("Inbox") return end
    if name=="Shared files" then places.go("Files") return end
    if name=="Press" or name=="People" or name=="Agents" or name=="Sent" or name=="Messages" or name=="Replies" then places.go(name) return end
    if name=="Fleet" or name=="Inbox" or name=="Needs" or name=="Work" then showRig(name) return end
    places.close()
    chat.show(name)
end
function M.work() show("Work") end
function M.fleet() show("Fleet") end
local function button(label, fn, tone, id, disabled)
    return ds.Button {label,id=id,size="sm",tone=tone or "ghost",on_click=fn,disabled=disabled}
end
local function open(id)
    fire("open",{id=id})
    panel:set("")
end
local function j() return state:get().j end
local function project(s)
    local v=s.j
    local chats,archived,projects,children={},{},{},{}
    local seen,found={},{}
    local requests,running,tabs={},{},{}
    for _,card in ipairs(v.decisions or {}) do
        if card.owner then requests[card.owner]=true end
    end
    -- A strip tab can represent several sessions. Keep the badges on the
    -- actual owners, even when a different member or project is selected.
    for _,live in ipairs(v.sidebar_sessions or {}) do
        if live.waiting then requests[live.id]=true end
        if live.running then running[live.id]=true end
    end
    for _,t in ipairs(s.tabs or {}) do
        if t.here and t.online and t.session then
            local status=string.lower(t.session_status or "")
            tabs[t.session]=t
            if roles.needs_reply(status) then requests[t.session]=true end
            if roles.working(status) then running[t.session]=true end
        end
    end
    local device="jcode-"..s.name
    local active_cwd=if s.managed and v.sidebar_catalog then nil else v.working_dir
    local function add(path)
        if not path or path=="" then return nil end
        if not seen[path] then
            seen[path]=true
            table.insert(projects,{id=path,path=path,name=string.match(path,"[^/]+$") or path,device=device,git=s.workspace.cwd==path and s.workspace.head~=""})
        end
        return path
    end
    local function chat(row,root,depth)
        if found[row.id] then return end
        found[row.id]=true
        local here=row.id==v.session_id
        local cwd=row.working_dir or (if here then active_cwd else nil)
        local updated=(row.updated_at_ms or row.archived_at_ms or 0)/1000
        local tab=tabs[row.id]
        local seat=(s.seat_by_session and s.seat_by_session[row.id]) or (tab and tab.role)
        local status=string.lower(row.status or "")
        local swarm=string.lower(row.swarm_status or "")
        local activity=string.lower((seat and seat.status) or "")
        local waiting=requests[row.id] or roles.needs_reply(status) or roles.needs_reply(swarm) or roles.needs_reply(activity)
        local busy=running[row.id] or (here and v.running) or roles.working(status) or roles.working(swarm) or roles.working(activity)
        local title=if row.title and row.title~="" and row.title~=row.id then row.title else row.agent_label or row.id
        local role=roles.for_session(s,row.id,(seat and seat.role) or row.agent_label,row.parent_id,title)
        title=roles.sidebar_title(title,row.id,role,seat)
        local c={id=row.id, title=title,project=add(cwd),cwd=cwd,device=device,
            role_name=if role and title~=role.name then role.name else nil,
            role_icon=role and role.icon,role_color=role and role.color,role_emoji=role and role.emoji,
            swarm_project=if depth>0 and root and not root.archived then add(root.working_dir) else nil,
            updated=updated,created=updated,agent="jcode",harness="jcode",harness_session=row.id,
            provider_mark=if here then routes.mark(v.provider,v.model) else nil,
            status=if waiting then "input" elseif busy then "working" else nil,
            model=if here then v.model else nil, branch=if here then s.workspace.branch else nil}
        c.tab_status=roles.tab_status(tab,c.status)
        if row.archived then
            table.insert(archived,c)
            return
        end
        if row.parent_id then
            c.parent=row.parent_id
            children[row.parent_id]=children[row.parent_id] or {}
            table.insert(children[row.parent_id],c)
        end
        table.insert(chats,c)
    end
    if v.online or v.sidebar_catalog then
        local by_id,ordered={},{}
        local function remember(source)
            local id=source.id
            if not id or id=="" then return end
            if not by_id[id] then
                by_id[id]=table.clone(source)
                table.insert(ordered,by_id[id])
            end
            return by_id[id]
        end
        for _,row in ipairs(v.sidebar_catalog or v.catalog) do remember(row) end
        if s.managed and v.sidebar_catalog then
            for _,row in ipairs(v.catalog or {}) do
                -- Only the personal catalog can give an off-page seat a
                -- project. The seat's private cwd disappears on blur.
                if row.id==v.session_id and not by_id[row.id] then
                    remember({id=row.id,title=row.title,agent_label=row.agent_label})
                end
            end
        end
        if not s.managed or v.sidebar_catalog then
            for _,live in ipairs(v.sidebar_sessions or {}) do
                local row=remember(live)
                if row then row.working_dir=live.working_dir or row.working_dir end
            end
            -- The active catalog may omit a tab outside its first page.
            -- Only overlay sessions from this connection's own machine.
            for _, t in ipairs(s.tabs or {}) do
                if t.here and (t.online or t.parked) then
                    add(t.cwd)
                    local item=remember({id=t.session,title=t.title,working_dir=t.cwd,agent_label=t.agent_label})
                    if item then
                        if not item.title or item.title=="" then item.title=t.title end
                        item.working_dir=t.cwd or item.working_dir
                        if not item.agent_label or item.agent_label=="" then item.agent_label=t.agent_label end
                    end
                end
            end
        end
        if not s.managed or v.sidebar_workers then
            for _,w in ipairs(v.sidebar_workers or v.workers or {}) do
                local r=remember({id=w.session_id,title=w.agent_label,working_dir=w.working_dir})
                if r then
                    r.parent_id=w.parent_session_id or r.parent_id
                    r.swarm_status=w.status
                    if w.agent_label and w.agent_label~="" then r.agent_label=w.agent_label end
                end
            end
        end
        local current=remember({id=v.session_id,working_dir=active_cwd})
        if s.managed and current and (not current.title or current.title=="" or current.title==current.id) then
            -- An attached OpenRig chat can have no catalog. Its own tab
            -- already has the verified seat label for this connection.
            current.title="Agent chat"
            for _,t in ipairs(s.tabs or {}) do
                if t.id==s.id and t.here and t.online and t.managed and t.session==current.id
                    and t.title and t.title~="" and t.title~=current.id then
                    current.title=t.title
                    break
                end
            end
        end
        for _,r in ipairs(ordered) do
            -- An ID alone is not an openable chat. It can belong to a
            -- pruned or inaccessible parent, even in an otherwise live tree.
            if r.parent_id==r.id or (r.parent_id and not by_id[r.parent_id]) then
                r.parent_id=nil
            end
        end
        for _,r in ipairs(ordered) do
            local cursor,visited,depth=r,{},0
            while cursor and cursor.parent_id do
                if visited[cursor.id] then r.parent_id=nil depth=0 break end
                depth+=1
                visited[cursor.id]=true
                cursor=by_id[cursor.parent_id]
            end
            chat(r,cursor,depth)
        end
        add(s.draft.cwd)
    end
    sessions.now:set({state="ready",here=device,devices={{id=device,name=s.name,platform="macos",here=true,online=v.online}},
        projects=projects,projects_ready=true,chats=chats,archived=archived,children=children,
        places=s.places or {pinned={},sections={}},places_ready=true})
end
local Trace = require("@app/screens/chat/trace/view")
function M.install()
    preview.install()
    Trace.install()
    require("@app/screens/shell/agent_controls").install(show, showRig)
    chat.install()
    require("@app/screens/files/jcode").install()
    route.launched:set(true)
    route.new_chat(nil,nil,true)
    require("@app/screens/shell/activity").on:set(false)
    local old,previous,lastJump=nil,"",0
    -- These panel changes can happen entirely in the shell, without a server command.
    local lastPanel = ""
    local placeTab = nil
    ui.effect(function()
        local id=state:get().id
        if places.active() and (route.current:get().name == "settings" or panel:get() ~= "" or (placeTab and placeTab~=id)) then
            places.close()
        end
        placeTab = id
    end)
    ui.effect(function()
        local name = if route.current:get().name == "settings" then "Settings" else panel:get()
        if name == lastPanel then return end
        lastPanel = name
        local log = state:peek().diagnostics
        if log and log.enabled then fire("diagnostics", {action="panel", value=name}) end
    end)
    local selected,decision,lastTab=nil,nil,nil
    ui.effect(function()
        local c=route.chat:get()
        if c.name~="session" and c.name~="home" then return end
        local id=c.session
        if id==selected then return end
        selected=id
        if id then
            if id~=state:peek().j.session_id then open(id) end
        elseif state:peek().j.session_id then
            fire("new")
        end
    end)
    ui.effect(function()
        local s=state:get()
        project(s)
        local id=s.j.session_id
        if id~=old or lastTab~=s.id then
            if id then
                old,lastTab=id,s.id
                selected=id
                route.open_session(id)
            elseif s.j.online or s.j.status~="Connecting" then
                old,lastTab=nil,s.id
                selected=nil
                route.new_chat(nil,nil,true)
            end
        end
        if s.jump~=lastJump then lastJump=s.jump panel:set("") end
        local first=s.j.decisions[1]
        local nextId=if first and not s.managed then s.token..first.id.."/"..first.revision else nil
        if nextId~=decision then
            decision=nextId
            if nextId and not next(s.peers or {}) then
                panel:set("Decision")
            elseif panel:peek()=="Decision" then
                panel:set("")
            end
        end
    end)
    -- The inspector belongs to the window. Reapply its priority when
    -- Connect changes the route from Home to a restored split session.
    local inspected: string? = nil
    ui.effect(function()
        local chat=route.chat:get()
        local key=if view.inspecting() then chat.session or chat.name else nil
        if key and key~=inspected then require("@app/screens/shell/fit").panel_opened(false) end
        inspected=key
    end)
    require("@app/screens/chat/surfaces").install()
    ui.effect(function()
        local name=panel:get()
        if name=="Files" then
            local s=state:peek()
            local w=s.workspace
            -- Return to the editor that owns the file, caret and unsaved draft.
            -- Extra context folders have a separate read-only browser.
            if w.can_browse and not w.context_only and not s.managed and s.j.online
                and w.session~="" and w.session==s.j.session_id
                and require("@app/screens/panel").show_files() then
                panel:set("")
                return
            end
        end
        if previous=="OpenRig" and name~="OpenRig" and not Trace.work_visible() then fire("rig",{action="show",value=""}) end
        previous=name
        if name=="OpenRig" and not sectionRequested and state:peek().rig.section=="" then fire("rig",{action="show",value="Fleet"}) end
        sectionRequested=false
        local snapshot=state:peek()
        if (name=="Swarm" or name=="Results") and snapshot.j.session_id and not snapshot.managed and
            not snapshot.j.read_only and table.find(snapshot.j.capabilities or {}, "background_tasks_v1") then
            cmd("task_output")
        end
        if table.find({"Cache","Todos","Topics","Swarm"},name) then
            cmd("details",{panel=string.lower(name)})
        end
    end)
    local function command(id,title,key,fn)
        ui.command {id=id,menu="Jcode",title=title,key=key,run=fn}
    end
    command("split-previous","Show previous chat alongside","cmd+alt+\\",function()
        local splits=require("@app/screens/shell/split")
        local s=state:peek()
        for i=#s.tabs,1,-1 do
            local t=s.tabs[i]
            if t.here and t.pane~=s.pane and not table.find(splits.members:peek(),t.pane) then
                splits.drop(t.pane,s.pane,"left",false)
                return
            end
        end
    end)
    command("history","Earlier messages",nil,function()
        if require("@app/screens/chat/markers").restore_view(state:peek()) then return end
        if j().earlier then cmd("earlier") end
    end)
    command("root","Go to root chat",nil,function()
        local id=state:peek().root
        if id then open(id) end
    end)
    command("park","Swap draft with parked text",nil,function()fire("park")end)
    command("topics","Side questions",nil,function()show("Topics")end)
    command("results","Turn results and diffs",nil,function()show("Results")end)
    command("queue","Jcode queue",nil,function()show("Queue")end)
    command("decision","Pending Jcode requests",nil,function()show("Decision")end)
    command("hosts","Connections","cmd+shift+h",function()show("Hosts")end)
    command("fleet","Fleet","cmd+shift+f",function()show("Fleet")end)
    command("inbox","Core requests",nil,function()show("Inbox")end)
    command("mail","Inbox","cmd+shift+i",function()places.go("Inbox")end)
    command("sent","Sent to agents",nil,function()places.go("Sent")end)
    command("messages","Agent messages",nil,function()places.go("Messages")end)
    command("replies","Your replies",nil,function()places.go("Replies")end)
    command("press","Press",nil,function()places.go("Press")end)
    command("shared-files","Shared files",nil,function()places.go("Files")end)
    command("people","People",nil,function()places.go("People")end)
    command("agents","OpenRig agents",nil,function()places.go("Agents")end)
    command("agent-controls","Agent controls…",nil,function()route.settings("agent-controls")end)
    command("voice","Voice settings…",nil,function()route.settings("voice")end)
    command("models","Jcode models",nil,function()show("Models")end)
    command("skills","Skills",nil,function()show("Skills")end)
    command("mode","Modes",nil,function()show("Mode")end)
    command("tools","Tools and MCP",nil,function()show("Tools")end)
    command("routing","Routing and limits",nil,function()show("Routing")end)
    command("cache","Cache usage",nil,function()show("Cache")end)
    command("context","Context",nil,function()show("Context")end)
    command("workers","Workers",nil,function()show("Swarm")end)
    command("changes","Git changes",nil,function()show("Git")end)
    command("files","Open files",nil,function()show("Files")end)
    command("dismiss","Dismiss inspector","cmd+.",function()
        if not require("@app/screens/chat/agent_menu").close() and not places.back() and not preview.close() and not Trace.key({key="Escape"}) then show("") end
    end)
    command("session-trace","Session trace","cmd+alt+t",function()
        if j().session_id then fire("trace",{action="open_session"}) end
    end)
    command("close","Detach from Jcode",nil,function()fire("close")end)
    command("theme","Next appearance",nil,function()
        local scheme=require("@app/screens/shell/appearance").scheme
        scheme:set(if ui.theme.kind()=="dark" then "light" else "dark")
    end)
end
function M.connection()
    local function start() return j().can_start_jcode and j().status=="Offline" end
    local function choose() show("Hosts") end
    local function connect(e)
        if j().online then choose()
        elseif start() then
            if not e or (e.clicks or 1)==1 then fire("start_jcode") end
        elseif j().status~="Connecting" and j().status~="Recovering" then fire("connect") end
    end
    local function host()
        local s=state:get()
        return if (s.j.machine or {}).transport=="This Mac" or s.name=="This Mac" then "Local" else s.name or "Local"
    end
    local function caption()
        if j().online then return host() end
        if start() then return "Start Jcode" end
        if j().status=="Recovering" then return "Reconnecting…" end
        if j().status=="Connecting" then return "Connecting…" end
        return if host()=="Local" then "Connect to Jcode" else "Connect to "..host()
    end
    local function label() return if j().online then "Choose host" else caption() end
    return ui.row {grow=1,min_w=0,h=30,items="center",gap="$zeron.space.hair",
        ui.button {id="connect",label=label,grow=1,min_w=0,h_full=true,px="$space.1",
            rounded="$radius.lg",cursor="pointer",items="center",direction="row",gap="$space.2",
            bg=function()return if panel:get()=="Hosts" then "$zeron.secondary.bg" else "#00000000" end,
            hover={bg="$hover"},on_click=connect,
            ui.presence(host,function(seed) return require("@ds/avatar"){seed=seed,size=20,label=seed} end),
            ui.text {caption,text_size="$font.size.sm",weight="$font.weight.medium",grow=1,min_w=0,truncate=true,
                color=function()return if j().online then "$text.primary" else "$zeron.tone.accent.ink" end},
            ui.show(function()return j().online end,function()
                return ds.Icon {name="alt-arrow-down",size=13,color="$text.secondary"}
            end)},
        ui.show(function()return not j().online end,function()
            return ds.IconButton {icon="alt-arrow-down",label="Choose host",size="sm",tone="quiet",on_click=choose}
        end)}
end
function M.controls(size)
    return ui.row {gap="$zeron.island.gap",items="center",
        ds.IconButton {id="fleet",icon="remote-server",label="OpenRig Fleet",tooltip="OpenRig Fleet",tone="bar",w=size,h=size,on_click=function()show("Fleet")end},
        ds.IconButton {id="inbox",icon="inbox",label="OpenRig Inbox",tooltip="Core requests",tone="bar",w=size,h=size,on_click=function()show("Inbox")end}}
end
local titles = { Hosts = "Connections", Topics = "Side questions", Decision = "Requests", Swarm = "Active work",
    Mode = "Modes", Tools = "Tools and MCP", Results = "Turn results", Routing = "Accounts", Todos = "Tasks",
    Cache = "Cache usage", Branches = "Switch branch", Queue = "Message delivery" }
local function body()
    local kit={state=state,j=j,cmd=cmd,fire=fire,show=show,button=button,panel=panel,
        skill=chat.skill,pins=chat.pins,text=chat.text,cwd=chat.cwd,open=open,
        has=function(name)return table.find(j().capabilities or {},name)~=nil end}
    local function files()return workspace(state,fire,panel)end
    return ui.switch(panel,{
        Decision=function()return panels.decisions(kit)end,
        Report=function()return require("@app/screens/chat/surfaces").pinned()end,
        Git=files, Branches=files, Files=files, Terminal=files,
        OpenRig=function()return require("@app/astra_rig")(state,fire,panel)end,
    },function()return panels.view(kit)end)
end
local function header()
    return ui.row { w_full=true,items="center",pl="$space.1",shrink=0,
        ds.Text {function()return titles[panel:get()] or panel:get()end,style="body",weight="$font.weight.semibold",grow=1},
        ds.IconButton { icon="close",id="session-action-close",label="Close",tooltip="Close  ⌘.",size="sm",tone="quiet",on_click=function()show("")end },
    }
end
local function warning()
    return ui.show(function()return state:get().notice~="" or (j().error~=nil and panel:get()~="OpenRig")end,function()
        return ds.Text {function()return j().error or state:get().notice end,wrap=true,tone="danger"}
    end)
end
function M.inspector(width)
    return ui.show(function()return view.inspecting() and route.current:get().name~="settings" end,function()
        return ui.column {
            id="jcode-inspector", absolute=true,top=0,bottom=0,right=0,w=width,
            rounded="$zeron.inset.radius",border=1,border_color="$zeron.inset.edge",bg="$zeron.inset.bg",
            px="$space.3",py="$space.2",gap="$space.2",overflow="hidden",
            ui.show(function()return panel:get()~="OpenRig" end,header),warning(),body()}
    end)
end
function M.in_chat(session)
    return ui.presence(function()
        if j().session_id ~= session:get() or route.current:get().name=="settings" then return nil end
        local name=view.in_chat()
        return if name then ui.json.encode({state:get().token,name}) else nil
    end,function()
        local name=panel:peek()
        if name=="Report" then return body() end
        local function height()
            local cap=math.max(96,math.floor(((ui.window.size:get() or {}).height or 720)*0.44))
            if name=="Queue" then
                if state:get().managed or j().read_only then return 82 end
                local force = j().running and table.find(j().capabilities or {}, "force_stop_turn_v1")
                return math.min(cap,if j().unconfirmed_id or j().rollout or force then 156 else 82)
            end
            if name=="Topics" then return math.min(cap,90+math.max(1,#(j().topics or {}))*70) end
            if name=="Todos" then return math.min(cap,86+math.max(1,#((j().todos or {}).todos or {}))*39) end
            return math.min(cap,380)
        end
        return ui.column {
            id="session-action", w_full=true,h=height,min_h=0,shrink=0,overflow="hidden",
            bg=if state:get().managed then "$zeron.inset.bg" else nil,
            rounded=if state:get().managed then "$zeron.inset.radius" else nil,
            px="$space.3",pt="$space.2",pb="$space.1",gap="$space.1",
            header(),warning(),body(),ui.div{h=1,w_full=true,bg="$border.subtle",shrink=0}}
    end)
end
M.show = show
return M
