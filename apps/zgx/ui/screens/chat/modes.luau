-- Jcode exposes the catalog and confirms which session modes are active.
-- A draft can stage its first mode without opening a session.
local ds = require("@ds")
local Menu = require("@ds/menu")
local Resize = require("@ds/resize_edge")
local Origin = require("@app/screens/chat/skills_origin")
local Skills = require("@app/screens/chat/skills")

local function query(text)
    if string.match(text,"^%s*/mode$") then return "" end
    return string.match(text,"^%s*/mode%s+(.-)%s*$")
end

local function pins(c)
    local j = c.state:get().j
    if not j or not j.online or j.read_only then return {} end
    if not j.session_id and c.pinned:get() and c.skill:get() ~= "" then return {c.skill:get()} end
    return Skills.context(j).pinned or {}
end

local function items(c,filter)
    local j = c.state:get().j
    local by, rows, seen = {}, {}, {}
    for _, skill in ipairs(j.skills or {}) do
        local name = Skills.info(skill)
        if name then by[name] = skill end
    end
    local function add(name, group)
        if not name or seen[name] or name == "off" then return end
        local info = Origin.info(by[name])
        local tip = (info.label or "") .. (if info.location then "\n" .. info.location else "")
        local keywords = tip .. " " .. (info.description or "")
        if not string.find(string.lower(name .. " " .. keywords), filter, 1, true) then return end
        seen[name] = true
        local _, glyph = Skills.info(by[name] or name)
        table.insert(rows,{name=name, icon=glyph or (if group=="Skills" then "magic-stick" else "pin"),
            origin=info.origin,tip=tip,keywords=keywords,group=group,owner=Skills.owner(c.state:get()),index=#rows+1})
    end
    for _, change in ipairs(Skills.context(j).pending or {}) do add(change.name,"Pending") end
    for _, name in ipairs(pins(c)) do add(name,"Active") end
    for _, modes in {true,false} do
        for _, skill in ipairs(j.skills or {}) do
            local name,_,mode = Skills.info(skill)
            if mode==modes then add(name,if modes then "Modes" else "Skills") end
        end
    end
    return rows
end

return function(c,allowed,actions)
    local choice = ui.use_state("")
    local offset = ui.use_state(0)
    local filter = ui.computed(function()
        local s = c.state:get()
        if not s.j or not s.j.online or s.managed or s.j.read_only or not table.find(s.j.capabilities or {}, "runtime_commands") then return nil end
        local q = query(c.text:get())
        return q and string.lower(q)
    end)
    local function visible() return filter:get()~=nil end
    -- /mode is also Jcode's explicit command for pinning a regular skill.
    local rows = ui.computed(function()return if visible() then items(c,filter:get()) else {} end)
    local listBody = ui.ref()
    local edge = Resize.new {
        id="mode-resize", label="Resize mode picker", min=84,
        initial=function() return 258 end, max=function() return Resize.maxHeight(40) end,
        content=function() return listBody.height or 0 end, enabled=visible,
    }
    local changed = false
    ui.effect(function()
        filter:get()
        choice:set("")
        changed=false
        offset:set(0)
    end)
    local function toggle(row)
        local s = c.state:peek()
        if not row or Skills.owner(s)~=row.owner or not allowed() or not visible() then return end
        choice:set(row.name)
        changed=true
        if row.group == "Pending" then
            c.cmd("cancel_pin", {name=row.name})
        elseif not s.j.session_id and c.pinned:peek() and c.skill:peek()==row.name then
            c.skill:set("")
            c.pinned:set(false)
        elseif not s.j.session_id or Skills.session(s.j) then
            Skills.select(c,row.name,true)
        end
    end
    local function key(e)
        if not visible() or not allowed() then return false end
        local list,rowIndex = rows:peek(),1
        for i,row in ipairs(list) do
            if row.name==choice:peek() then rowIndex=i break end
        end
        if e.key=="Escape" or (e.key=="Enter" and not e.shift) then
            if e.key=="Enter" and not changed and filter:peek()~="" and #list>0 then toggle(list[rowIndex]) end
            c.text:set("")
        elseif e.key=="Tab" then
            toggle(list[rowIndex])
        elseif e.key=="ArrowUp" or e.key=="ArrowDown" then
            if #list>0 then
                rowIndex=(rowIndex-1+(if e.key=="ArrowUp" then -1 else 1))%#list+1
                choice:set(list[rowIndex].name)
                local lines,at,last={},1,nil
                for i,row in ipairs(list) do
                    if row.group~=last then table.insert(lines,"heading") last=row.group end
                    table.insert(lines,"row")
                    if i==rowIndex then at=#lines end
                end
                Menu.reveal(offset,lines,at,7,ui.theme.get("zeron.menu.row") or 28,edge.limit())
            end
        else
            return false
        end
        return true
    end
    local picker = ui.show(visible,function()
        return ui.column {id="mode-picker",relative=true,w_full=true,px="$space.2",pt="$space.2",focus_on_press=false,
            ui.scroll {id="mode-scroll",w_full=true,max_h=edge.limit,offset=offset,
              ui.column {ref=listBody,w_full=true,shrink=0,
                ui.each(rows,function(row)
                    local i=row.index
                    local function active()return row.name==choice:get() or (choice:get()=="" and i==1)end
                    local last=rows:peek()[i-1]
                    return ui.column {w_full=true,
                        if not last or last.group~=row.group then Menu.Heading {row.group,first=i==1} else nil,
                        Menu.Row {id="mode-"..row.name,icon=row.icon,label=row.name,lit=active,
                            checked=function()return table.find(pins(c),row.name)~=nil end,
                            trail=if row.origin then {ds.Badge {row.origin,max_w=92,tooltip=row.tip}} else nil,
                            focus_on_press=false,on_click=function()toggle(row)end}}
                end,{w_full=true,gap="$zeron.list.gap",key=function(r)return r.owner.."/"..r.group.."/"..r.name.."/"..r.tip.."/"..r.index end}),
                ui.show(function()return #rows:get()==0 end,function()
                    return ds.Text {"No matching modes",style="caption",tone="secondary"}
                end)}},
            ui.div {w_full=true,h=1,bg="$zeron.composer.edge"},
            edge.handle}
    end)
    local function has_skill()
        return c.skill:get() ~= "" and not c.pinned:get()
    end
    local skill = ui.show(has_skill, function()
        return ds.Button {id="next-skill",size="xs",tone="secondary",shape="pill",
            label=function()return c.skill:get() .. " · Next prompt only" end,tooltip="Remove skill",
            on_click=function() if allowed() then c.skill:set("") end end,
            ds.Icon {name="magic-stick",size=12},
            ui.text {function()return c.skill:get()end,max_w=145,truncate=true,text_size="$font.size.xs"},
            ds.Icon {name="close",size=11}}
    end)
    local control, attach = require("@app/screens/chat/composer_menu")(c, allowed, pins, items, actions)
    return {key=key, visible=visible, picker=picker, control=control, attach=attach, skill=skill, has_skill=has_skill}
end
