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
    local result={(if not j.session_id then j.pending_model else nil) or j.model or "Choose a model"}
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

-- Account selection is session-scoped. Until the first turn the SDK publishes
-- only the settings supported by every eligible account for the draft.
function M.efforts(j)
    if not j.session_id then return j.draft_efforts or {} end
    if j.pending_model then return {} end
    local match, count = nil, 0
    for _, r in ipairs(j.routes or {}) do
        if r.available and r.model == j.model and r.provider == j.provider then
            count += 1
            if not r.account or serving(j, r.account) or not j.account then match = r end
        end
    end
    if not match or (not j.account and match.account and count > 1) then return {} end
    return match.reasoning_efforts or {}
end

function M.speeds(j)
    local modes = {}
    if j.session_id and j.pending_model then return modes end
    for _, option in ipairs(j.speed_options or {}) do
        if option.availability == "available" then table.insert(modes, option.mode) end
    end
    return modes
end

function M.can_switch(j)
    return not j.running or not j.session_id or table.find(j.capabilities or {}, "queued_model_switch_v1") ~= nil
end

local marks = {
    anthropic="provider-anthropic", openai="provider-openai", gemini="provider-gemini",
    google="provider-gemini", openrouter="provider-openrouter", xai="provider-xai", deepseek="provider-deepseek",
}
-- Only the compact toolbar uses these names. Routing, picker entries and
-- tooltips always keep the exact ID, including provider prefixes and dates.
local compact = {
    ["claude-opus-4-5"]="Opus 4.5", ["claude-opus-4-6"]="Opus 4.6", ["claude-opus-4-8"]="Opus 4.8",
    ["claude-opus-5"]="Opus 5", ["claude-opus-5-5"]="Opus 5.5", ["claude-opus-5-6"]="Opus 5.6",
    ["claude-sonnet-4-6"]="Sonnet 4.6", ["claude-sonnet-5-5"]="Sonnet 5.5", ["claude-sonnet-5-6"]="Sonnet 5.6",
    ["claude-haiku-4-5"]="Haiku 4.5", ["claude-haiku-5-5"]="Haiku 5.5",
    ["gpt-5"]="GPT-5", ["gpt-5.4"]="GPT-5.4", ["gpt-5.5"]="GPT-5.5", ["gpt-5.6"]="GPT-5.6",
    ["gpt-5.3-codex"]="GPT-5.3 Codex", ["gpt-5.6-sol"]="GPT-5.6 Sol", ["gpt-5.6-terra"]="GPT-5.6 Terra",
}
function M.model_label(id)
    return compact[id] or id or "Jcode"
end

function M.mark(provider, model)
    if not provider then return nil end
    local key=string.lower(provider)
    if key=="anthropic" and compact[model] and string.match(model,"^claude%-") then return "claude" end
    return marks[key]
end

function M.available(j, model)
    local listed = false
    for _, route in ipairs(j.routes or {}) do
        if route.model == model then
            if route.available then return true end
            listed = true
        end
    end
    return not listed and table.find(j.models or {}, model) ~= nil
end

function M.blocked(j)
    local id = j.pending_model or j.model
    if not id then return nil end
    local reason
    for _, r in ipairs(j.routes or {}) do
        if r.model ~= id then continue end
        if r.available then return nil end
        reason = if r.detail and r.detail~="" then r.detail else "Model unavailable"
    end
    if not reason and not j.session_id and j.pending_model and #(j.models or {})>0 and not table.find(j.models,id) then
        return "Saved model unavailable · "..id
    end
    return reason
end

function M.catalog(j)
    local models, sources, providers, seen = {}, {}, {}, {}
    local current = j.pending_model or j.model
    local efforts, speeds = M.efforts(j), M.speeds(j)
    local routes = {}
    for _, route in ipairs(j.routes or {}) do
        local group = routes[route.model] or {sources={}}
        routes[route.model] = group
        if route.available then
            if not group.available then group.sources={} end
            group.available=true
        elseif group.available then
            continue
        elseif route.detail and route.detail~="" then
            group.reason=route.detail
        end
        if not route.provider then continue end
        local key = "provider/" .. route.provider
        if not table.find(group.sources, key) then table.insert(group.sources, key) end
        if not providers[key] then
            providers[key] = {id=key, label=route.provider, mark=M.mark(route.provider), tab_label=route.provider}
            table.insert(sources, providers[key])
        end
    end
    local ids = j.models or {}
    local blocked = M.blocked(j)
    if blocked and current and not table.find(ids,current) then
        ids = table.clone(ids)
        table.insert(ids,current)
    end
    for _, id in ipairs(ids) do
        local group = routes[id]
        if seen[id] then continue end
        seen[id] = true
        local item = {value=id, label=id, harness="jcode", sources=if group then group.sources else {}, disabled=not M.can_switch(j)}
        if (group and not group.available) or (id==current and blocked) then
            item.disabled, item.reason = true, (group and group.reason) or blocked or "Model unavailable"
        end
        if #item.sources == 1 then
            local source = providers[item.sources[1]]
            item.provider = {id=source.id, name=source.label}
            item.mark = source.mark
        end
        if id == current and not item.reason then
            item.fast = table.find(speeds, "standard") ~= nil and table.find(speeds, "fast") ~= nil
            if #efforts > 0 then
                item.effort, item.efforts = j.effort or "default", {}
                if not j.effort and not table.find(efforts, "default") then
                    table.insert(item.efforts, {value="default", label="Default"})
                end
                for _, value in ipairs(efforts) do
                    table.insert(item.efforts, {value=value, label=value})
                end
            end
        end
        table.insert(models, item)
    end
    local harnesses = {{id="jcode", label="Jcode", auto=false, tab_label="All"}}
    if #sources > 1 then
        for _, source in ipairs(sources) do table.insert(harnesses, source) end
    end
    return {state="ready", complete=true, models=models, harnesses=harnesses}
end

-- A configured credential is still meaningful when the daemon offers no
-- matching route. A meter explains a hold but never grants access.
local function hold(row,model)
    if row.login then return "Sign in again" end
    local full, percent = nil, 0
    for _,w in ipairs(row.windows or {}) do
        local cap = if w.unit=="percent" then 100 else w.limit
        if cap and cap>0 and w.used and w.used/cap>percent then
            full,percent=w,w.used/cap
        end
    end
    if full and percent>=0.9 then
        return (full.window or "Quota").." · "..count(percent*100).."% used"..
            (if full.resets_at then " · reset "..date(full.resets_at) else "")
    end
    return row.reason or (if model then "Not offered for "..model else "Not offered by this server")
end

function M.picker(j,model)
    local rows,seen={},{}
    local routing,choice=j.routing or {},j.route_decision or {}
    local canPin=table.find(j.capabilities or {},"routing_v1")~=nil and not j.pending_model
    local function add(id,windows,default)
        local row=seen[id]
        if not row then
            row={id=id,email=id,account=id,available=false}
            seen[id]=row
            table.insert(rows,row)
        end
        if windows and #windows>0 then row.windows=windows end
        row.default=row.default or default
        return row
    end
    for _,a in ipairs(routing.accounts or {}) do add(a.id,a.windows) end
    for _,group in ipairs(routing.api_keys or {}) do
        for _,k in ipairs(group.keys or {}) do add(k.account,k.windows,k.active) end
    end
    for _,r in ipairs(j.routes or {}) do
        if not r.account then continue end
        local row=add(r.account)
        if r.model==model then
            if r.available then
                row.available,row.info=true,r.detail
            elseif r.detail and r.detail~="" then
                row.reason=r.detail
            end
        end
        if not r.available and r.detail then
            if string.find(r.detail,"run /login",1,true) or string.find(string.lower(r.detail),"login expired",1,true) then row.login=true end
            if string.find(r.detail,"(runtime-error",1,true) then row.reason="Waiting after a runtime error" end
        end
    end
    for _,row in ipairs(rows) do
        local first=row.windows and row.windows[1]
        local cap=first and (first.limit or (if first.unit=="percent" then 100 else nil))
        row.used=if cap and cap>0 and first.used then math.clamp(first.used/cap,0,1) else nil
        row.active=serving(j,row.id)
        row.plan=if row.id==choice.pending then "Pending" elseif row.active then "Serving" elseif row.id==choice.account then "Next" else nil
        row.can_switch=row.available and canPin
        row.disabled=not row.can_switch
        local info=if row.id==choice.account then choice.reason else row.info
        row.reason=if not row.available then hold(row,model) else nil
        row.detail=row.reason or (if info and info~="" then info.." · " else "")..usage(row.windows)
    end
    return rows
end

local function activeMeters(j)
    for _,r in ipairs(j.routes or {}) do
        if r.model==j.model and r.provider==j.provider and serving(j,r.account) then return meters(j,r.account) end
    end
    return "Quota unknown"
end
local function action(c,r)
    return ui.show(function()return r.account~=nil and c.j().session_id~=nil and c.has("routing_v1") end,function()
        local function disabled()
            local j=c.j()
            return not r.available or j.pending_model~=nil or (r.model~=nil and r.model~=j.model)
        end
        return ds.Button {"Use account",label="Use account",disabled=disabled,size="sm",tone="ghost",
            on_click=function()
                local now=c.j()
                if disabled() then return end
                for _,row in ipairs(M.picker(now,now.model)) do
                    if row.id==r.account and row.can_switch then c.cmd("route",{account=r.account}) return end
                end
            end}
    end)
end

function M.routing(c)
    return column(title(function()return summary(c.j())end),
        row(c.button("Auto account",function()c.cmd("route",{})end),
            c.button("Refresh",function()c.cmd("models")end)),
        ui.show(function()return #((c.j().routing or {}).problems or {})>0 end,function()
            return text(function()return table.concat((c.j().routing or {}).problems or {},"\n")end)
        end),
        each(function()local j=c.j() return M.picker(j,j.model)end,function(a,_,now)
            return ui.row {w_full=true,items="start",py="$space.2",gap="$space.2",
                ui.column {grow=1,min_w=0,basis=0,gap="$space.1",
                    title(function()
                        return a.account..(if now:get().active then " · Serving" elseif now:get().default then " · Default" else "")
                    end),
                    text(function()local v=now:get() return v.reason or usage(v.windows)end)},
                action(c,a)}
        end,function(a)return a.account.."/"..tostring(a.can_switch)end),
        each(function()return (c.j().routing or {}).budgets or {} end,function(a,_,now)
            return column(title(a.name.." · "..a.scope), text(function()return window(now:get())end))
        end,function(a)return a.scope.."/"..a.name end))
end

function M.models(c)
    local q,provider,showHidden=ui.use_state(""),ui.use_state(""),ui.use_state(false)
    local function key(r)
        local bookmark = c.state:get().bookmark_key or ""
        local host = string.match(bookmark, "^draft:([^:]+)") or string.match(bookmark, "^[^:]+") or ""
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
        if not j.session_id then return r.available and r.model==(j.pending_model or j.model) end
        return r.available and j.model==r.model and j.provider==r.provider and
            (not r.account or serving(j,r.account)) and not j.pending_model
    end
    return column(title(function()return summary(c.j())end),
        text(function()return activeMeters(c.j())end),
        ui.show(function()return c.j().pending_model~=nil and c.j().session_id~=nil end,function()
            return row(text(function()return "Pending for next turn · "..(c.j().pending_model or "")end),
                c.button("Cancel switch",function()c.cmd("cancel_model")end))
        end),
        ui.show(function()local j=c.j() return not j.session_id and (j.pending_model~=nil or j.route_blocked) end,function()
            return row(c.button("Use server defaults",function()c.cmd("cancel_model")end))
        end),
        row(c.button("Quota",function()c.show("Usage")end),c.button("Routing",function()c.show("Routing")end,"ghost","route-accounts"),
            c.button(function()return if showHidden:get() then "Hide excluded" else "Show hidden" end,function()showHidden:toggle()end)),
        ds.TextField {value=q,placeholder="Find a model",input_id="route-search",w_full=true,autofocus=true,
            on_key=function(e)if e.key=="Escape" then c.show("") return true end return false end},
        ui.row {gap=8,w_full=true,items="start",
            ui.column {w=112,gap=4,each(sources,function(name)
                return c.button(name,function()provider:set(name)end,"secondary")
            end,function(name)return name end)},
            -- The inspector already scrolls. A second scroll view kept the
            -- collapsed height after choosing a draft model and clipped its controls.
            ui.column {grow=1,basis=0,min_w=0,each(choices,function(r,_,now)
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
                        local function efforts()
                            return (if c.j().session_id then now:get().reasoning_efforts else c.j().draft_efforts) or {}
                        end
                        return column(ui.show(function()return #efforts()>0 end,function()
                            return title(function()return "Effort · "..(c.j().effort or "Default")end)
                        end),each(efforts,function(e)
                            return c.button(e,function()c.cmd("effort",{effort=e})end,"secondary")
                        end),ui.show(function()return #c.j().speed_options>0 end,function()
                            return title(function()return "Speed · "..(c.j().speed or "Default")end)
                        end),each(function()return c.j().speed_options end,function(v)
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
