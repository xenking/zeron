local S = require("@app/screens/chat/trace/style")
local Routes = require("@app/screens/chat/routes")
local tip = require("@ds/tooltip").of
local U = {}

local function count(n)
	if n == nil then return "—" end
	local reverse = string.reverse(string.format("%.0f",n))
	local grouped = string.reverse(string.gsub(reverse,"(%d%d%d)","%1 "))
	return (string.gsub(grouped,"^ ",""))
end

local function compact(n,partial)
	if n == nil or n < 1000 then return count(n) end
	local unit, symbol = 1e3, "K"
	if n >= (if partial then 1e9 else 999950000) then unit, symbol = 1e9, "B"
	elseif n >= (if partial then 1e6 else 999950) then unit, symbol = 1e6, "M" end
	-- A lower bound must not round up, even across unit boundaries.
	local value = if partial then math.floor(n/(unit/10))/10 else n/unit
	return string.gsub(string.format("%.1f", value), "%.0$", "") .. symbol
end

local function costLabel(r)
	if r.cost_kind == "api_equivalent" then return "API equiv." end
	if r.cost_kind == "estimate" then return "Est. cost" end
	if r.cost_kind == "mixed" then return "Cost*" end
	for _, a in ipairs(r.amounts or {}) do
		if a.cost_kind == "estimate" or a.cost_kind == "mixed" then return "Est. cost" end
	end
	return "Cost"
end

local symbols = { USD = "$", EUR = "€", GBP = "£" }
local function amount(a, exact)
	if a.cost == nil or not a.currency then return "—" end
	local prefix = (if a.partial then "≥" else "") .. (symbols[a.currency] or (a.currency .. " "))
	if not exact and not a.partial and a.cost > 0 and a.cost < 0.0001 then return "<" .. prefix .. "0.0001" end
	local value
	if (exact or a.partial) and a.cost_nanos then
		-- Keep a large or sub-cent receipt exact even past Luau's integer precision.
		local digits = a.cost_nanos
		digits = string.rep("0",math.max(0,10-#digits)) .. digits
		value = string.sub(digits,1,-10) .. "." .. string.sub(digits,-9)
		if not exact and a.cost >= 0.0001 then
			local digitsAfterPoint = if a.cost < 0.01 then 4 else 3
			value = string.sub(value,1,#value - 9 + digitsAfterPoint)
		end
	elseif exact then value = string.format("%.9f", a.cost)
	elseif a.cost < 0.01 then value = string.format("%.4f", a.cost)
	else value = string.format("%.3f", a.cost) end
	value = string.gsub(value, "(%.%d%d.-)0+$", "%1")
	return prefix .. value
end

local function cost(r, exact)
	local entries = r.amounts or {}
	if #entries == 0 then return amount(r,exact) end
	if #entries > 1 and not exact then return tostring(#entries) .. " currencies" end
	local items = {}
	for _, a in ipairs(entries) do table.insert(items, amount(a, exact)) end
	return table.concat(items,"  ·  ")
end

local function name(g)
	local label = if g.model then Routes.model_label(g.model) else "Unknown model"
	return label .. (if g.provider and g.provider ~= g.model then "  /  " .. g.provider else "")
end

local function tally(n,partial,short)
	return (if n and partial then "≥" else "") .. (if short then compact(n,partial) else count(n))
end
local function values(g)
	local label = if g.input then " in" elseif g.prompt_tokens then " in incl. cache" elseif g.raw_input then " raw in" else " in"
	return tally(g.input or g.prompt_tokens or g.raw_input,g.tokens_partial) .. label .. "  ·  "
		.. tally(g.output,g.tokens_partial) .. " out  ·  " .. tally(g.cached_input,g.cache_partial) .. " cached"
end

function U.detail(c, detail)
	return ui.show(function() return detail().usage ~= nil end, function()
		return S.text(function()
			local u, bits = detail().usage or {}, {}
			if u.model and u.model~=detail().title then table.insert(bits,u.model) end
			if u.provider and u.provider~=u.model then table.insert(bits,u.provider) end
			local function add(n,label) if n then table.insert(bits,count(n).." "..label) end end
			add(u.input or u.prompt_tokens or u.raw_input,if u.input then "in" else "prompt")
			add(u.output,"out")
			add(u.cached_input,"cached")
			if not u.input and not u.output then add(u.tokens,"tokens") end
			if u.cost or #(u.amounts or {})>0 then table.insert(bits,costLabel(u).." "..cost(u,true)) end
			if #bits==0 then return "Usage was not recorded for this request." end
			return table.concat(bits,"  ·  ")
		end,"$text.primary")
	end)
end

local function line(c,group, narrow)
	local function g() return if group then group:get() or {} else {} end
	local function col(get, grow)
		return ui.row { w = function() return math.max(1,(c.width()-76)*(grow or 1)/7.2) end, min_w = 0,
			justify = if grow then "start" else "end",
			tooltip = tip(get), S.caption(get, if group then "$text.primary" else "$text.secondary") }
	end
	if narrow then
		return ui.column { w_full = true, gap = ui.raw(2, "Compact rows in the model breakdown"), py = "$space.1",
			S.text(function() return name(g()) .. "  ·  " .. S.count(g().calls or 0,"call") .. "  ·  " .. cost(g(),true) end),
			S.text(function() return values(g()) end, "$text.secondary") }
	end
	return ui.row { w_full = true, gap = "$space.2", items = "center", h = 24,
		col(function() return if group then name(g()) else "Model" end, 2.2),
		col(function() return if group then count(g().calls) else "Calls" end),
		col(function() return if group then (if g().input then tally(g().input,g().tokens_partial) elseif g().prompt_tokens then tally(g().prompt_tokens,g().tokens_partial) .. "*" elseif g().raw_input then tally(g().raw_input,g().tokens_partial) .. " raw" else "—") else "Input" end),
		col(function() return if group then tally(g().output,g().tokens_partial) else "Output" end),
		col(function() return if group then tally(g().cached_input,g().cache_partial) else "Cached input" end),
		col(function() return if group then cost(g(),true) else costLabel(c.data().totals or {}) end),
	}
end

local function list(c)
	local function m() return c.data().totals or {} end
	local groups = ui.computed(function() return m().by_model or {} end)
	local function note()
		local t, items = m(), {}
		if #(t.amounts or {}) > 1 then table.insert(items,cost(t,true)) end
		if costLabel(t) == "Cost*" then table.insert(items, "* Includes estimated API costs.") end
		if t.cost_kind == "api_equivalent" then table.insert(items, "Estimated at API rates.") end
		if (t.unattributed_calls or 0) > 0 then
			table.insert(items, S.count(t.unattributed_calls,"call") .. " without a known model.")
		elseif t.by_model_partial and #groups:get() > 0 then table.insert(items,"Some usage is unattributed.") end
		if t.usage_partial and #groups:get() > 0 then table.insert(items,"Partial usage.") end
		if (t.models_omitted or 0) > 0 then table.insert(items, S.count(t.models_omitted,"model") .. " omitted.") end
		for _, group in ipairs(groups:get()) do
			if not group.input and group.prompt_tokens then table.insert(items, "* Input includes cached tokens.") break end
		end
		if #groups:get() == 0 and #items == 0 then table.insert(items,"No per-model usage was reported.") end
		return table.concat(items, "  ")
	end
	return ui.column { id = "trace-usage", w_full = true, min_w = 0, px = "$space.2", py = "$space.1", gap = ui.raw(2, "Narrow summary wraps to two rows"),
		ui.show(function() return #groups:get() > 0 end, function()
			return ui.presence(function() return if c.width() < 630 then "small" else "wide" end, function(mode)
				local narrow = mode == "small"
				return ui.column { w_full = true,
					if not narrow then line(c,nil,false) else nil,
					ui.each(groups, function(_, _, item) return line(c,item,narrow) end,
						{ w_full = true, key = function(g) return (g.provider or "") .. "\0" .. (g.model or "") end }),
				}
			end,{ w_full = true })
		end),
		ui.show(function() return note() ~= "" end, function() return S.text(note, "$text.secondary") end),
	}
end

function U.summary(c)
	local function m() return c.data().totals or {} end
	local function toggle() c.showUsage:toggle() end
	local function details() return c.showUsage:get() end
	local function usage()
		local t = m()
		-- The reducer pairs requests before summing. Independent partial
		-- input/output/cache counters can cover different requests.
		return t.tokens_excluding_cache or t.tokens
	end
	local function includesCache()
		return m().tokens ~= nil and m().tokens_excluding_cache == nil
	end
	local function timing()
		local t, v = m(), {}
		if t.observed_elapsed_ms or t.observed_active_ms then table.insert(v,"≥ is a lower bound from independent clocks.") end
		if t.active_ms then table.insert(v,S.time(t.active_ms,true) .. (if t.partial then " observed" else " active")) end
		if t.tool_ms then table.insert(v,S.time(t.tool_ms,true) .. " in tools") end
		if t.waiting_ms then table.insert(v,S.time(t.waiting_ms,true) .. " waiting") end
		table.insert(v,"Overlapping intervals count once in active time.")
		return table.concat(v,"  ·  ")
	end
	local function width(last)
		local columns = if c.width() >= 780 then 9 elseif c.width() >= 647 then 7 elseif last then 3 else 4
		return math.max(1,(c.width()-18-columns+1)/columns)
	end
	local function tile(id,label,value,tooltip,action,selected,danger)
		local last = id == "errors" or id == "turns" or id == "models" or id == "steps" or id == "agents" or id == "tools"
		local function lit() return selected and selected() end
		return (if action then ui.button else ui.column) {
			id = "trace-" .. id, label = if action then tooltip else nil, tooltip = tip(tooltip),
			min_w = 0, w = function() return width(last) end, rounded = 0,
			px = "$space.1", py = 0, h = 40,
			direction = "column", gap = ui.raw(1, "Fit the label and value in the fixed metric row"), items = "start", justify = "center",
			bg = function() return if lit() then "$zeron.tone.accent.wash" else "#00000000" end,
			hover = if action then { bg = "$hover" } else nil, cursor = if action then "pointer" else nil, on_click = action,
			ui.row { w_full = true, items = "center", gap = "$space.1", min_w = 0,
				S.caption(label),
				if id == "cost" then require("@ds").Icon {
					name = function() return if lit() then "alt-arrow-up" else "alt-arrow-down" end, color = "$text.secondary", size = 11 } else nil,
			},
			ui.text { value, literal = true, text_size = "$font.size.sm", weight = "$font.weight.medium", w_full = true,
				color = function() return if danger and danger() then "$danger" elseif lit() then "$zeron.tone.accent.ink" else "$text.primary" end,
				tabular = true, min_w = 0, truncate = true },
		}
	end
	local function sep() return ui.div { w = 1, bg = "$border", self = "stretch", shrink = 0 } end
	local function filter(key)
		return function() c.send("filter", nil, if c.data().filter == key then "all" else key) end
	end
	local function failed() return c.data().status_filter=="failed" or c.data().filter=="error" end
	local function toggleFailed() c.send("status",nil,if failed() then "all" else "failed") end
	local function amountRow()
		return ui.row { w = function() return (width(false)+1)*(if c.width()>=780 then 5 else 4)-1 end, min_w = 0,
			tile("duration", "Elapsed", function()
				local t = m()
				if t.duration_ms then return S.time(t.duration_ms) end
				if t.observed_elapsed_ms then return "≥"..S.time(t.observed_elapsed_ms) end
				return "Partial"
			end,timing),
			ui.show(function() return c.width()>=780 end,function()
				return ui.row {sep(),tile("active","Active",function()
					local t=m()
					if t.active_ms then return S.time(t.active_ms) end
					if t.observed_active_ms then return "≥"..S.time(t.observed_active_ms) end
					return "Partial"
				end,timing)}
			end),
			sep(), tile("cost",function() return costLabel(m()) end,function() return cost(m(),false) end,
				function() return costLabel(m()) .. "  " .. cost(m(),true) .. "  ·  Usage by model" end,toggle,details),
			sep(), tile("tokens",function()
				if includesCache() then return if width(false)<90 then "All tokens" else "Total tokens" end
				if m().tokens_excluding_cache then return if width(false)<119 then "Uncached" else "Uncached tokens" end
				return "Tokens"
			end,
				function() return tally(usage(),m().tokens_partial,true) end,function()
					if includesCache() then return tally(m().tokens,m().tokens_partial) .. " including cache" end
					if not usage() then return "No complete request usage" end
					local text = count(usage()) .. " input + output, excluding cache hits"
					if (m().cached_input or 0)>0 then text ..= "  ·  " .. count(m().tokens) .. " including cache" end
					return text
				end,toggle,details),
			sep(), tile("cached",function() return if width(false)<90 then "Cached" else "Cached input" end,function() return tally(m().cached_input,m().cache_partial,true) end,
				function() return tally(m().cached_input,m().cache_partial) .. " tokens read from cache" end,toggle,details),
		}
	end
	local function counters()
		local flow, session = c.page().mode == "workflow", c.page().mode == "session"
		return ui.row { w = function() return (width(true)+1)*(if c.width()>=780 then 4 else 3)-1 end, min_w = 0,
			ui.show(function() return c.width()>=780 end,function()
				return ui.row {
					if session then tile("tools","Tools",function() return count(m().tools) end,"Filter tool calls",filter("tool"))
					elseif flow then tile("waits","Waits",function() return count(m().waits) end,"Filter waits",filter("wait"))
					else tile("steps","Steps",function() return count(m().steps) end,"Recorded steps"),
					sep()}
			end),
			if flow then tile("steps","Attempts",function() return count(m().attempts) end,"Recorded attempts for workflow steps")
			else tile("models",function() return if width(true)<90 then "LLM calls" else "Model calls" end,function() return count(m().models) end,"Usage by model", toggle) ,
			sep(),
			if flow then tile("agents","Participants",function() return count(m().participants) end,"Known participants across hosts")
			elseif session then tile("turns","Turns",function() return count(m().turns) end,"Turns in the loaded history")
			else tile("tools","Tool calls",function() return count(m().tools) end,"Filter tool calls", filter("tool"),
				function() return c.data().filter == "tool" end),
			sep(), tile("errors","Errors",function() return count(m().failures) end,"Filter failed calls",toggleFailed,failed,function() return (m().failures or 0)>0 end),
		}
	end
	local function noWorkflowReceipts()
		local t=m()
		return c.page().mode=="workflow" and t.cost==nil and t.tokens==nil and #(t.amounts or {})==0
	end
	local function brief()
			return ui.row {w_full=true,gap="$space.3",items="center",flex_wrap=true,py="$space.1",
				S.caption(function() return "Elapsed  "..S.time(m().duration_ms or m().observed_elapsed_ms) end,"$text.primary"),
				S.caption(function() return "Active  "..S.time(m().active_ms or m().observed_active_ms) end,"$text.primary"),
				S.caption(function()return S.count(m().attempts or 0,"attempt") end),
				S.caption(function()return S.count(m().participants or 0,"participant") end),
				S.chip("errors",function()return S.count(m().failures or 0,"error") end,toggleFailed,failed,"$danger")}
	end
	local function measured()
	return ui.column { w_full = true, min_w = 0,
		S.rule(),
		ui.presence(function() return if c.width() >= 647 then "wide" else "small" end,function(layout)
			if layout == "wide" then
				return ui.row { w_full = true, min_w = 0, amountRow(), sep(), counters() }
			end
			return ui.column { w_full = true, min_w = 0,
				ui.row { w_full = true, amountRow() }, S.rule(),
				ui.row { w_full = true, counters() } }
		end,{w_full = true}),
		ui.show(details, function() return ui.column { w_full = true, S.rule(), list(c) } end),
		S.rule(),
	}
	end
	return ui.presence(function() return if noWorkflowReceipts() then "brief" else "usage" end,
		function(mode) return if mode=="brief" then brief() else measured() end,{w_full=true})
end

return U
