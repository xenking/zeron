-- Jcode exposes the catalog and confirms which session modes are active.
-- A draft can stage its first mode without opening a session.
local ds = require("@ds")
local Menu = require("@ds/menu")
local Dropdown = require("@ds/dropdown")
local Resize = require("@ds/resize_edge")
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
    for _, skill in ipairs(j.skills or {}) do by[Skills.info(skill)] = skill end
    local function add(name, group)
        if seen[name] or name == "off" or not string.find(string.lower(name), filter, 1, true) then return end
        seen[name] = true
        local _, glyph = Skills.info(by[name] or name)
        table.insert(rows,{name=name, icon=glyph or (if group=="Skills" then "magic-stick" else "pin"),
            group=group,owner=c.state:get().token,index=#rows+1})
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

return function(c,allowed)
    local choice = ui.use_state("")
    local offset = ui.use_state(0)
    local filter = ui.computed(function()
        local s = c.state:get()
        if not s.j or not s.j.online or s.managed or s.j.read_only or not table.find(s.j.capabilities or {}, "runtime_commands") then return nil end
        local q = query(c.text:get())
        return q and string.lower(q)
    end)
    local function visible() return filter:get()~=nil end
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
        if not row or s.token~=row.owner or not allowed() or not visible() then return end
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
                            focus_on_press=false,on_click=function()toggle(row)end}}
                end,{w_full=true,gap="$zeron.list.gap",key=function(r)return r.owner.."/"..r.group.."/"..r.name.."/"..r.index end}),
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
    local function control(view,chip)
        local function supports() return has_skill() or Skills.available(view.j()) end
        local function can_once() return Skills.can_once(view.j()) end
        local function pending(name)
            for _, change in ipairs(Skills.context(view.j()).pending or {}) do
                if change.name == name then return true end
            end
            return false
        end
        local function first_change() return (Skills.context(view.j()).pending or {})[1] end
        local function icon()
            if first_change() then return "clock-circle" end
            local first = pins(c)[1]
            if not first then return "tuning" end
            for _, skill in ipairs(view.j().skills or {}) do
                local name, glyph = Skills.info(skill)
                if name == first and glyph then return glyph end
            end
            local _, fallback = Skills.info(first)
            return fallback or "pin"
        end
        local function label()
            local change = first_change()
            if change then return change.name .. " · " .. (if change.enabled then "Pin" else "Unpin") .. " after this turn" end
            local names = pins(c)
            return if #names == 0 then "Mode & skills" else table.concat(names, ", ") .. " · Pinned"
        end
        local function short()
            local change = first_change()
            if change then return change.name end
            local names = pins(c)
            return (names[1] or "") .. (if #names > 1 then " +" .. (#names - 1) else "")
        end
        return ui.show(supports,function()
            local value = ui.use_state(nil)
            local menu
            local function choose(name, alt)
                value:set(nil)
                if not view.active() then return end
                if pending(name) then view.cmd("cancel_pin", {name=name}) return end
                for _, row in ipairs(items(c,"")) do
                    if row.name ~= name then continue end
                    local pin = (row.group ~= "Skills") ~= alt
                    if pin and not view.has("runtime_commands") or not pin and not can_once() then return end
                    if pin and not view.j().session_id and c.pinned:peek() and c.skill:peek() == name then
                        c.skill:set("")
                        c.pinned:set(false)
                    else
                        Skills.select(c,name,pin)
                    end
                    if not pin then menu.open:set(false) end
                    return
                end
            end
            return Dropdown {
                resize={id="skills-resize",label="Resize skills"},
                label="Mode & skills", search="Find a skill", value=value, width=300, placement=view.place,
                keep_open=true,
                trigger=function(state)
                    menu=state
                    return chip("jcode-composer-menu",label,menu.toggle,
                        ds.Icon {name=icon,size=15,
                            color=function()return if first_change() or #pins(c)>0 then "$accent" else "currentColor" end},
                        ui.show(function()return (first_change() or #pins(c)>0) and view.width()>=520 end,
                            ui.text {short,color="$accent",max_w=84,truncate=true}))
                end,
                on_open=function()if view.active() then Skills.refresh(c) end end,
                items=function()
                    local list={}
                    for _, row in ipairs(items(c,"")) do
                        local pin = row.group ~= "Skills"
                        local tag = if pending(row.name) then "Cancel pending" elseif row.group=="Active" then "Unpin" elseif pin then "Pin" else "Once"
                        if not view.j().session_id and c.skill:get()~="" and c.skill:get()~=row.name then
                            tag="Replace · "..tag
                        end
                        table.insert(list, {value=row.name,label=row.name,icon=row.icon,tag=tag,
                            disabled=not pending(row.name) and (if pin then not view.has("runtime_commands") else not can_once())})
                    end
                    return list
                end,
                extra_when=function()return can_once() and view.has("runtime_commands") end,
                extra=ui.show(function()return can_once() and view.has("runtime_commands") end,
                    ds.Text {"⌥↵ to swap Pin and Once",style="caption",tone="secondary",px="$space.2",py="$space.1"}),
                on_choose=function(name)choose(name,false)end,
                on_alt_choose=function(name)choose(name,true)end,
            }
        end)
    end
    return {key=key,visible=visible,picker=picker,control=control,skill=skill,has_skill=has_skill}
end
