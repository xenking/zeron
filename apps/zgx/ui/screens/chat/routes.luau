-- The active label comes from the runtime. The default key, the next
-- routing decision and a pending model change are independent facts.
local ds=require("@ds")
local Accounts=require("@app/screens/chat/accounts")
local M={}
local favorites=ui.persist("jcode.models.favorites",{})
local hidden=ui.persist("jcode.models.hidden",{})
local legacyFavorites=ui.persist("model_favorites",{})

local function text(label)
    return ds.Text {label,style="caption",tone="secondary",wrap=true,w_full=true,selectable=true}
end
local function title(label)
    return ds.Text {label,style="body",weight="$font.weight.semibold",wrap=true,w_full=true}
end
local function column(...)
    return ui.column {w_full=true,gap="$zeron.space.tight",...}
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
local serving=Accounts.serving
local meterData=Accounts.windows

-- Account selection is session-scoped. Until the first turn the SDK publishes
-- only the settings supported by every eligible account for the draft.
function M.efforts(j)
    if not j.session_id then return j.draft_efforts or {} end
    if j.pending_model or not Accounts.tunable(j) then return {} end
    return j.session_efforts or {}
end

function M.unverified(j, mode)
    for _, option in ipairs(j.speed_options or {}) do
        if option.mode == mode then return option.availability == "unknown" end
    end
    return false
end

function M.speeds(j)
    local modes = {}
    if j.session_id and (j.running or j.pending_model or not Accounts.tunable(j, true)) then return modes end
    if j.speed and j.speed ~= "standard" then table.insert(modes, "standard") end
    if j.session_id and not Accounts.tunable(j) then return modes end
    for _, option in ipairs(j.speed_options or {}) do
        local offered = option.availability == "available" or (option.availability == "unknown"
            and table.find(j.speed_probes or {}, option.mode))
        if offered and not table.find(modes, option.mode) then table.insert(modes, option.mode) end
    end
    return modes
end

function M.show_speed(j)
    local choices = M.speeds(j)
    return #choices > 1 or (#choices == 1 and choices[1] ~= (j.speed or "standard"))
end

-- Standard is the off state of either paid tier. Use the runtime offer
-- for this model and account, never the union of all catalog routes.
function M.speed_toggles(j)
    local modes = {}
    for _, mode in ipairs(M.speeds(j)) do
        if mode == "fast" or mode == "ultrafast" then table.insert(modes, mode) end
    end
    return modes
end

function M.choose_speed(c, value)
    local j = c.j()
    if M.blocked(j) or not table.find(M.speeds(j), value) then return end
    local mode = if value == j.speed then "standard" else value
    if mode ~= (j.speed or "standard") then c.cmd("speed", { mode = mode }) end
end

function M.can_switch(j)
    return not j.running or not j.session_id or table.find(j.capabilities or {}, "queued_model_switch_v1") ~= nil
end

local marks = {
    anthropic="provider-anthropic", openai="provider-openai", gemini="provider-gemini",
    google="provider-gemini", openrouter="provider-openrouter", xai="provider-xai", deepseek="provider-deepseek",
}
-- Friendly names are for display only. Search, routing and favorites keep exact IDs.
local compact = {
    ["claude-opus-4-5"]="Opus 4.5", ["claude-opus-4-6"]="Opus 4.6", ["claude-opus-4-8"]="Opus 4.8",
    ["claude-opus-5"]="Opus 5", ["claude-opus-5-5"]="Opus 5.5", ["claude-opus-5-6"]="Opus 5.6",
    ["claude-sonnet-4-6"]="Sonnet 4.6", ["claude-sonnet-5-5"]="Sonnet 5.5", ["claude-sonnet-5-6"]="Sonnet 5.6",
    ["claude-haiku-4-5"]="Haiku 4.5", ["claude-haiku-5-5"]="Haiku 5.5",
    ["gemini-3.1-pro"]="Gemini 3.1 Pro",
    ["gpt-5"]="GPT-5", ["gpt-5.4"]="GPT-5.4", ["gpt-5.5"]="GPT-5.5", ["gpt-5.6"]="GPT-5.6",
    ["gpt-5.3-codex"]="GPT-5.3 Codex", ["gpt-5.6-sol"]="GPT-5.6 Sol", ["gpt-5.6-terra"]="GPT-5.6 Terra",
    ["gpt-6.2-sol"]="GPT-6.2 Sol", ["gpt-6.3-astra"]="GPT-6.3 Astra", ["gpt-6.3-luna"]="GPT-6.3 Luna",
}
function M.model_label(id)
    return compact[id] or id or "Jcode"
end

function M.mark(provider, model)
    if not provider then return nil end
    local key=Accounts.provider_key(provider)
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

local function pending(j,r)
    return r.account==j.pending_account and r.provider==j.pending_provider and r.api_method==j.pending_api_method
end

-- SetModel preserves a draft's account. Only a deliberate route choice may
-- replace it, even when another account offers the very same model.
function M.supports_pending(j,id)
    if j.session_id or not j.pending_account then return true end
    if not Accounts.exact(j) then return false end
    local found=false
    for _,r in ipairs(j.routes or {}) do
        if r.available and r.model==id and pending(j,r) then
            if found then return false end
            found=true
        end
    end
    return found
end

function M.blocked(j)
    local id = j.pending_model or j.model
    if not id then return nil end
    if (#(j.routes or {})>0 or #(j.models or {})>0 or not Accounts.exact(j)) and not M.supports_pending(j,id) then
        return "Saved account unavailable · "..Accounts.short(j.pending_account)
    end
    local reason
    for _, r in ipairs(j.routes or {}) do
        if r.model ~= id then continue end
        if r.available then return nil end
        reason = if r.detail and r.detail~="" then r.detail else "Model unavailable"
    end
    if not reason and not j.session_id and j.pending_model and #(j.models or {})>0 and not table.find(j.models,id) then
        return "Saved model unavailable · "..id
    end
    return if reason then Accounts.mask(reason) else nil
end

function M.catalog(j)
    local models, sources, providers, seen = {}, {}, {}, {}
    local accounts, used = {}, {}
    local names = {anthropic="Anthropic", openai="OpenAI"}
    local current = j.pending_model or j.model
    local efforts = M.efforts(j)
    local routes = {}
    for _, route in ipairs(j.routes or {}) do
        local group = routes[route.model] or {sources={}}
        routes[route.model] = group
        if route.available then
            if not group.available then group.sources,group.provider={},nil end
            group.available=true
        elseif group.available then
            continue
        elseif route.detail and route.detail~="" then
            group.reason=Accounts.mask(route.detail)
        end
        if not route.provider then continue end
        -- Provider tabs are unions, including when an unavailable anonymous
        -- route is superseded by a working account route for the same model.
        local provider = Accounts.provider_source(route.provider)
        if not providers[provider] then
            local label = names[Accounts.provider_key(route.provider)] or route.provider
            providers[provider] = {id=provider, label=label, mark=M.mark(label), tab_label=label, provider=label}
            table.insert(sources, providers[provider])
            accounts[provider] = {}
        end
        local label = providers[provider].label
        if group.provider == nil then group.provider=label
        elseif group.provider ~= label then group.provider=false end
        if not table.find(group.sources, provider) then table.insert(group.sources, provider) end
        local key = Accounts.source(j,route)
        if key ~= provider then
            if not table.find(group.sources, key) then table.insert(group.sources, key) end
            if not providers[key] then
                local name = Accounts.short(route.account)
                if string.lower(name)==string.lower(label) then name ..= " · Account" end
                providers[key] = {id=key, label=name, mark=M.mark(label), tab_label=name,
                    account=route.account, provider=label, method=route.api_method,
                    left=Accounts.remaining(meterData(j,route.account))}
                table.insert(accounts[provider], providers[key])
            end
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
        local item = {value=id, label=M.model_label(id), harness="jcode", sources=if group then group.sources else {}, disabled=not M.can_switch(j)}
        if (group and not group.available) or (id==current and blocked and not group) then
            item.disabled, item.reason = true, (group and group.reason) or blocked or "Model unavailable"
        end
        local provider = if group then group.provider else nil
        for _, key in ipairs(item.sources) do used[key]=true end
        if provider then
            item.provider = {id=provider, name=provider}
            item.mark = M.mark(provider,id)
        end
        if id == current and not item.reason then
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
    for _, source in ipairs(sources) do
        if not used[source.id] then continue end
        table.insert(harnesses, source)
        for _, account in ipairs(accounts[source.id]) do
            if used[account.id] then table.insert(harnesses, account) end
        end
    end
    if #harnesses == 2 then table.remove(harnesses) end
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
    local canPin=Accounts.can_pick(j)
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
    for _,a in ipairs(routing.accounts or {}) do
        local item=add(a.id,a.windows)
        item.policy=({switch="Switch at limit",ask="Ask at limit",block="Block at limit"})[a.on_limit]
    end
    for _,group in ipairs(routing.api_keys or {}) do
        for _,k in ipairs(group.keys or {}) do
            local item=add(k.account,k.windows,k.active)
            item.provider=group.provider
        end
    end
    for _,r in ipairs(j.routes or {}) do
        if not r.account then continue end
        local row=add(r.account)
        row.provider = row.provider or r.provider
        if r.model==model then
            row.offered=true
            if r.available then
                if row.route and (row.route.provider~=r.provider or row.route.api_method~=r.api_method) then
                    local other=table.clone(row)
                    row.ambiguous,other.ambiguous=true,true
                    table.insert(rows,other)
                    row=other
                end
                row.route,row.provider=r,r.provider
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
    for _,report in ipairs(j.account_reports or {}) do
        if report.account and seen[report.account] then seen[report.account].report=report end
    end
    for _,row in ipairs(rows) do
        row.provider=row.provider or string.match(row.id,"^([^:]+)") or ""
        row.report=seen[row.id].report
        row.windows=Accounts.windows(j,row.account)
        row.left=Accounts.remaining(row.windows)
        row.used=if row.left then 1-row.left else nil
        row.name=Accounts.short(row.account)
        if row.ambiguous and row.route then row.name ..= " · "..Accounts.method(row.route.api_method) end
        row.key=if row.route then Accounts.source(j,row.route).."/"..row.id else "unavailable/"..row.id
        local pin=j.route_pin
        row.pinned=if pin then pin.account==row.id and (not row.route or (pin.api_method==row.route.api_method
                    and pin.provider==row.route.provider))
            else j.pending_account==row.id and (not row.route or (j.pending_provider==row.route.provider
                    and j.pending_api_method==row.route.api_method))
        row.active=serving(j,row.id)
        row.plan=if row.id==choice.pending then "Pending"
            elseif row.pinned and pin and pin.scope=="server" then "Server"
            elseif row.active then "In use" elseif row.pinned then "Pinned"
            elseif row.id==choice.account then "Next" elseif row.default then "Default" else nil
        row.can_switch=row.available and canPin
        row.disabled=not row.can_switch
        local info=if row.id==choice.account then choice.reason else row.info
        row.info=info
        row.reason=if not row.available then Accounts.mask(hold(row,model)) else nil
        row.detail=row.reason or Accounts.mask((if info and info~="" then info.." · " else "")..usage(row.windows))
    end
    return rows
end

-- Keep provider totals out of every list of selectable routing identities.
function M.accounts(j)
    local rows=M.picker(j,j.pending_model or j.model)
    for i,report in ipairs(j.account_reports or {}) do
        if not report.account and report.provider then
            local name=Accounts.mask(report.provider)
            table.insert(rows,{key="report/"..i.."/"..name,name=name,provider=name,report=report,
                windows=Accounts.windows(j,nil,report),plan="Provider",disabled=true,can_switch=false})
        end
    end
    for _,budget in ipairs((j.routing or {}).budgets or {}) do
        local label=Accounts.mask((budget.name or "Budget").." · "..(budget.scope or "Shared"))
        table.insert(rows,{key="budget/"..label,name=label,provider=label,windows={budget},
            plan="Budget",disabled=true,can_switch=false})
    end
    return rows
end

-- Older builds kept two different kinds of stars. Read both as defaults
-- until the user makes an explicit choice for this exact host and route.
local function preference(s,r)
    local bookmark = s.bookmark_key or ""
    local host = string.match(bookmark, "^draft:([^:]+)") or string.match(bookmark, "^[^:]+") or ""
    local old = host.."/"..(r.provider or "").."/"..(r.api_method or "").."/"..r.model
    local key = r.preference_key or old
    local star,excluded=favorites:get()[key],hidden:get()[key]
    if star==nil then star=favorites:get()[old] or legacyFavorites:get()[r.model] end
    if excluded==nil then excluded=hidden:get()[old] end
    return {key=key,starred=star==true,hidden=excluded==true}
end

local function selected(j,r)
    if not r.available then return false end
    if not j.session_id then
        return r.model==(j.pending_model or j.model) and (not j.pending_account or pending(j,r))
    end
    return j.model==r.model and Accounts.provider(j,r.provider) and
        (serving(j,r.account) or (not r.account and (not j.serving_account or j.auth_method == "api_key"))) and not j.pending_model
end

-- A source-specific star applies only to that route. All and Favorites
-- represent the union, so removing a star there clears the visible variants.
function M.preferences(s,showHidden)
    local j,groups,offered=s.j or {},{},{}
    local hasHidden=false
    local function add(r)
        local id=r.model
        local variants=groups[id] or {}
        groups[id]=variants
        if r.available and not offered[id] then
            offered[id]=true
            table.clear(variants)
        elseif not r.available and offered[id] then return end
        local pref=preference(s,r)
        if pref.hidden then
            hasHidden=true
            if not showHidden and not selected(j,r) then return end
        end
        local source,provider=Accounts.source(j,r),Accounts.provider_source(r.provider)
        for _,key in ipairs({"jcode",provider,if source~=provider then source else nil}) do
            local row=variants[key] or {keys={},starred=false,hidden=true}
            row.hidden=row.hidden and pref.hidden
            variants[key]=row
            row.starred=row.starred or pref.starred
            table.insert(row.keys,pref.key)
        end
    end
    for _,r in ipairs(j.routes or {}) do add(r) end
    for _,id in ipairs(j.models or {}) do
        if not groups[id] then add({model=id,available=true}) end
    end
    return {groups=groups,hasHidden=hasHidden}
end

function M.toggle(row,field)
    if not row then return end
    local store=if field=="hidden" then hidden else favorites
    local list=table.clone(store:peek())
    for _,key in ipairs(row.keys) do list[key]=not row[field] end
    store:set(list)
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
