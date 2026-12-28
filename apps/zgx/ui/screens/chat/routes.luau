-- The active label comes from the runtime. The default key, the next
-- routing decision and a pending model change are independent facts.
local ds=require("@ds")
local M={}
local favorites=ui.persist("jcode.models.favorites",{})
local hidden=ui.persist("jcode.models.hidden",{})

local function text(label)
    return ds.Text {label,style="caption",tone="secondary",wrap=true,w_full=true,selectable=true}
end
local function title(label)
    return ds.Text {label,style="body",weight="$font.weight.semibold",wrap=true,w_full=true}
end
local function column(...)
    return ui.column {w_full=true,gap=6,...}
end
local function row(...)
    return ui.row {w_full=true,flex_wrap=true,gap=4,items="center",...}
end
local function each(get,build,key)
    return ui.each(ui.computed(get),build,{key=key,gap=5,w_full=true})
end
local function date(t)
    if type(t)~="number" then return "unknown" end
    local ok,value=pcall(os.date,"%b %d · %H:%M",t)
    return if ok and value then value else "unknown"
end
local function count(value)
    return if type(value)=="number" then string.format("%.2f",value):gsub("%.?0+$","") else "Unknown"
end
local function window(meter)
    local cap=meter.limit or (if meter.unit=="percent" then 100 else nil)
    local remaining=if cap and meter.used~=nil then count(cap-meter.used) else "Unknown"
    local period=if meter.window=="month" then "Monthly" else meter.window or "Window"
    local used=if meter.used~=nil then " · "..count(meter.used).." used" else ""
    return period.." · "..remaining.." left / "..count(cap).." "..(meter.unit or "")..used.." · reset "..date(meter.resets_at)
end
local function usage(meters)
    local list={}
    for _,v in ipairs(meters or {}) do table.insert(list,window(v)) end
    return if #list>0 then table.concat(list,"\n") else "Quota unknown"
end
local function serving(j,account)
    if not account or not j.account then return false end
    return account==j.account or (j.provider and account==j.provider..":"..j.account)
end
local function summary(j)
    local route=j.route_decision or {}
    local result={j.model or "Choose a model"}
    if j.account or j.provider then table.insert(result,"Serving · "..(j.account or j.provider)) end
    if route.account then table.insert(result,"Next · "..route.account.." · "..(route.reason or "")) end
    if route.pending then table.insert(result,"Pending account · "..route.pending) end
    for _,warning in ipairs(route.warnings or {}) do table.insert(result,warning) end
    return table.concat(result,"\n")
end
local function meterData(j,account)
    local routing=j.routing or {}
    for _,group in ipairs(routing.api_keys or {}) do
        for _,key in ipairs(group.keys or {}) do
            if key.account==account and key.windows then return key.windows end
        end
    end
    for _,entry in ipairs(routing.accounts or {}) do
        if entry.id==account then return entry.windows end
    end
end
local function meters(j,account)
    return usage(meterData(j,account))
end

-- The native model picker owns its own keyboard focus, dropdown, private
-- label masking and usage ring. Give it only public routing metadata.
function M.picker(j,model)
    local list,seen={},{}
    local nextChoice=j.route_decision or {}
    local canPin=table.find(j.capabilities or {},"routing_v1")~=nil
    for _,r in ipairs(j.routes or {}) do
        local account=r.account
        if not account or r.model~=model then continue end
        if seen[account] then
            seen[account].can_switch=seen[account].can_switch or (r.available and canPin)
            continue
        end
        local active=serving(j,account)
        local windows=meterData(j,account)
        local first=windows and windows[1]
        local cap=first and (first.limit or (if first.unit=="percent" then 100 else nil))
        local percent=if cap and cap>0 and first.used then math.clamp(first.used/cap,0,1) else nil
        local status=if active then "Serving" elseif account==nextChoice.account then "Next" else nil
        local info=if account==nextChoice.account then nextChoice.reason else r.detail
        if account==nextChoice.pending then status="Pending" end
        local row={id=account,email=account,plan=status,used=percent,active=active,can_switch=r.available and canPin,
            detail=(if info and info~="" then info.." · " else "")..usage(windows)}
        table.insert(list,row)
        seen[account]=row
    end
    return list
end

local function activeMeters(j)
    for _,r in ipairs(j.routes or {}) do
        if r.model==j.model and r.provider==j.provider and serving(j,r.account) then return meters(j,r.account) end
    end
    return "Quota unknown"
end
local function action(c,r)
    return ui.show(function()return r.account~=nil and c.j().session_id~=nil and c.has("routing_v1") end,function()
        return ds.Button {"Use account",label="Use account",disabled=not r.available,size="sm",tone="ghost",
            on_click=function()if r.available then c.cmd("route",{account=r.account}) end end}
    end)
end

function M.routing(c)
    local function accounts()
        local j=c.j()
        local route=j.routing or {}
        local labels,byId={},{}
        local function add(id,windows,active)
            local item=byId[id]
            if not item then
                item={account=id,available=false,reasons={}}
                table.insert(labels,item)
                byId[id]=item
            end
            item.windows=windows or item.windows
            item.active=active or item.active
            return item
        end
        for _,a in ipairs(route.accounts or {}) do add(a.id,a.windows) end
        for _,g in ipairs(route.api_keys or {}) do
            for _,k in ipairs(g.keys or {}) do add(k.account,k.windows,k.active) end
        end
        for _,r in ipairs(j.routes or {}) do
            if r.account then
                local item=add(r.account)
                item.available=item.available or r.available
                if r.detail and r.detail~="" and not table.find(item.reasons,r.detail) then
                    table.insert(item.reasons,r.detail)
                end
            end
        end
        return labels
    end
    return column(title(function()return summary(c.j())end),
        row(c.button("Auto account",function()c.cmd("route",{})end),
            c.button("Refresh",function()c.cmd("models")end)),
        text(function()return table.concat((c.j().routing or {}).problems or {},"\n")end),
        each(accounts,function(a,_,now)
            return column(title(function()
                return a.account..(if serving(c.j(),a.account) then " · Serving" elseif now:get().active then " · Default" else "")
            end),text(function()return usage(now:get().windows)end),
                text(function()return table.concat(now:get().reasons,"\n")end),action(c,a))
        end,function(a)return a.account.."/"..tostring(a.available)end),
        each(function()return (c.j().routing or {}).budgets or {} end,function(a,_,now)
            return column(title(a.name.." · "..a.scope), text(function()return window(now:get())end))
        end,function(a)return a.scope.."/"..a.name end))
end

function M.models(c)
    local q,provider,showHidden=ui.use_state(""),ui.use_state(""),ui.use_state(false)
    local function key(r)
        local host=string.match(c.state:get().bookmark_key or "","^[^:]+") or ""
        return host.."/"..(r.provider or "").."/"..(r.api_method or "").."/"..r.model
    end
    local function toggle(set,r)
        local list=table.clone(set:peek())
        local id=key(r)
        list[id]=if list[id] then nil else true
        set:set(list)
    end
    local function sources()
        local list={"All"}
        for _,r in ipairs(c.j().routes) do
            if not table.find(list,r.provider) then table.insert(list,r.provider) end
        end
        return list
    end
    local function choices()
        local starred,others={},{}
        local needle=string.lower(q:get())
        local filter=provider:get()
        local routes=c.j().routes
        if #routes==0 then
            routes={}
            for _,m in ipairs(c.j().models) do table.insert(routes,{model=m,available=true}) end
        end
        for _,r in ipairs(routes) do
            local id=key(r)
            if (filter=="" or filter=="All" or r.provider==filter)
                and (not hidden:get()[id] or showHidden:get())
                and string.find(string.lower(r.model.." "..(r.account or "")),needle,1,true) then
                table.insert(if favorites:get()[id] then starred else others,r)
            end
        end
        for _,r in ipairs(others) do table.insert(starred,r) end
        return starred
    end
    local function selected(r)
        local j=c.j()
        return r.available and j.model==r.model and j.provider==r.provider and
            (not r.account or serving(j,r.account)) and not j.pending_model
    end
    return column(title(function()return summary(c.j())end),
        text(function()return activeMeters(c.j())end),
        ui.show(function()return c.j().pending_model~=nil end,function()
            return row(text(function()return "Pending for next turn · "..(c.j().pending_model or "")end),
                c.button("Cancel switch",function()c.cmd("cancel_model")end))
        end),
        row(c.button("Quota",function()c.show("Usage")end),c.button("Routing",function()c.show("Routing")end,"ghost","route-accounts"),
            c.button(function()return if showHidden:get() then "Hide excluded" else "Show hidden" end,function()showHidden:toggle()end)),
        ds.TextField {value=q,placeholder="Find a model",input_id="route-search",w_full=true,autofocus=true,
            on_key=function(e)if e.key=="Escape" then c.show("") return true end return false end},
        ui.row {gap=8,w_full=true,items="start",
            ui.column {w=112,gap=4,each(sources,function(name)
                return c.button(name,function()provider:set(name)end,"secondary")
            end,function(name)return name end)},
            ui.scroll {grow=1,basis=0,min_w=0,max_h=420,each(choices,function(r,_,now)
                return column(ds.Button {r.model,label=r.model,size="sm",tone="secondary",disabled=not r.available,
                    on_click=function()if r.available then c.cmd("set_model",{model=r.model})end end},
                    text(function()
                        local data=now:get()
                        local usageInfo=data.usage or {}
                        local used=usageInfo.last_used_unix_secs or usageInfo.last_selected_unix_secs
                        return (data.account or data.provider or "").." · "..(data.detail or "")..
                            (if used then "\nLast used · "..date(used) else "")
                    end),
                    row(c.button(function()return if favorites:get()[key(r)] then "Unstar" else "Star" end,
                            function()toggle(favorites,r)end),
                        c.button(function()return if hidden:get()[key(r)] then "Unhide" else "Hide" end,
                            function()toggle(hidden,r)end),action(c,r)),
                    ui.show(function()return selected(now:get())end,function()
                        return column(title("Effort"),each(function()return now:get().reasoning_efforts or {}end,function(e)
                            return c.button(e,function()c.cmd("effort",{effort=e})end,"secondary")
                        end),title("Speed"),each(function()return c.j().speed_options end,function(v)
                            return column(ds.Button {v.mode,label=v.mode,size="sm",tone="secondary",
                                disabled=v.availability~="available",on_click=function()c.cmd("speed",{mode=v.mode})end},
                                if v.reason then text(v.reason) else nil)
                        end,function(v)return v.mode.."/"..v.availability end))
                    end))
            end,function(r)return key(r).."/"..(r.account or "").."/"..tostring(r.available)end)},
        })
end

local function cacheTotals(t)
    local write=if t.cache_write_reported_requests==0 then "Unknown" else tostring(t.cache_write_tokens or "Unknown")
    local hit=if t.cache_hit_ratio~=nil then count(100*t.cache_hit_ratio).."%" else "Unknown"
    local price=if t.cost_micros then string.format("$%.4f",t.cost_micros/1000000) else "Unknown"
    local estimate=if (t.estimated_cost_requests or 0)>0 then " · includes estimates" else ""
    return "Read "..t.cache_read_tokens.." · Write "..write.." · Hit "..hit.."\n"..
        price.." · "..t.priced_requests.."/"..t.requests.." priced"..estimate
end
function M.cache(c,formatted)
    local function report()
        local d=c.j().details or {}
        if not d.total then return d.message or (if d.data then formatted(d.data,0) else "No cache usage reported yet.") end
        local lines={"Session and workers",cacheTotals(d.total)}
        for _,r in ipairs(d.by_session or {}) do
            table.insert(lines,"\n"..r.session_id)
            table.insert(lines,cacheTotals(r.totals))
        end
        for name,t in pairs(d.by_provider or {}) do
            table.insert(lines,"\n"..name)
            table.insert(lines,cacheTotals(t))
        end
        for _,r in ipairs(d.by_model or {}) do
            table.insert(lines,"\n"..r.provider.." · "..r.model)
            table.insert(lines,cacheTotals(r.totals))
        end
        return table.concat(lines,"\n")
    end
    return column(title("Cache usage"),text(report))
end
return M
