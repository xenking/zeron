-- A source filters the catalog. Only a model click or an explicit route choice
-- may pin an account. Keep the runtime, requested route and policy separate.
local ds = require("@ds")
local M = {}

function M.has(j, cap)
	return table.find(j.capabilities or {}, cap) ~= nil
end

function M.exact(j)
	return M.has(j, "route_pin_v1") and M.has(j, "runtime_info")
end

function M.can_pick(j)
	if not j.online or j.read_only or j.running or (j.session_id and j.pending_model) then return false end
	return M.exact(j) and (not j.route_pin or j.route_pin.scope ~= "server")
end

function M.serving(j, account)
	if not account or not j.session_id then return false end
	return account == j.serving_account
end

-- Group display aliases only. Credentials and route requests must keep the
-- exact provider, method and account tuple from the server.
function M.provider_key(name)
	local key = string.lower(name or "")
	return if key == "claude" then "anthropic" else key
end

function M.provider(j, name)
	return j.provider ~= nil and M.provider_key(j.provider) == M.provider_key(name)
end

function M.provider_source(name)
	return "provider/" .. M.provider_key(name)
end

function M.tunable(j, reset)
	local pin = j.route_pin
	return not pin or (not j.running and pin.scope == "session" and pin.model == j.model
		and M.serving(j, pin.account) and (reset or M.has(j, "route_pin_settings_v1")))
end

-- Mask email addresses in native menu labels, including their AX description.
function M.mask(value)
	return (string.gsub(value, "[%w%._%%+%-]+@[%w%.%-]+", function(email)
		local name, site = string.match(email, "^(.-)@(.+)$")
		return string.sub(name, 1, 1) .. "•••" .. (if #name > 2 then string.sub(name, -1) else "") ..
			"@" .. string.sub(site, 1, 1) .. "•••"
	end))
end

function M.short(id)
	if not id then return "" end
	return M.mask(string.match(id, "^[^:]+:(.+)$") or id)
end

function M.method(method)
	return string.match(method or "", "^[^@]+") or ""
end

local function part(s)
	return tostring(#s) .. ":" .. s
end

function M.source(j, route)
	if route.account and M.exact(j) then
		return "account/" .. part(route.provider or "") .. part(route.api_method or "") .. part(route.account)
	end
	return M.provider_source(route.provider)
end

-- Precedence is per period, unit and model class. An expired fresh window
-- must not resurrect an older copy, but other periods can still be useful.
function M.windows(j, id, report)
	local now, items, seen = os.time(), {}, {}
	local function add(windows)
		for _, w in ipairs(windows or {}) do
			local key = table.concat({ w.window, w.unit, w.model_class or "" }, "/")
			if seen[key] then continue end
			seen[key] = true
			if w.resets_at and w.resets_at <= now then continue end
			table.insert(items, w)
		end
	end
	if id then
		add((j.account_windows or {})[id])
		for _, info in ipairs(j.account_reports or {}) do
			if id == info.account then report = info break end
		end
	end
	if report then
		add(report.windows)
		local credits = report.credits
		if credits and credits.state == "known" then
			local function spend(label, data)
				if not data or not (data.used or data.balance or data.unlimited or data.limit) then return end
				add({ { window = label, unit = credits.unit, balance = data.balance, used = data.used,
					limit = data.limit, unlimited = data.unlimited, bonus = data.bonus,
					resets_at = credits.resets_at, estimated = credits.estimated } })
			end
			spend("Balance", credits)
			spend("On demand", credits.on_demand)
		end
	end
	if id then
		for _, group in ipairs((j.routing or {}).api_keys or {}) do
			for _, key in ipairs(group.keys or {}) do
				if key.account == id then add(key.windows) end
			end
		end
		for _, a in ipairs((j.routing or {}).accounts or {}) do
			if a.id == id then add(a.windows) end
		end
	end
	return if #items > 0 then items else nil
end

function M.cap(meter)
	return meter.limit or (if meter.unit == "percent" then 100 else nil)
end

function M.left(meter)
	local cap = M.cap(meter)
	if not cap or cap <= 0 or meter.unlimited then return nil end
	if meter.balance then return math.clamp(meter.balance / cap, 0, 1) end
	if not meter.used then return nil end
	return math.clamp((cap - meter.used) / cap, 0, 1)
end

-- Highlight the tightest reported window; an absent quota is never a full one.
function M.remaining(windows)
	local left
	for _, meter in ipairs(windows or {}) do
		local amount = M.left(meter)
		if amount and (not left or left > amount) then left = amount end
	end
	return left
end

function M.tone(left)
	return if not left then "$text.tertiary" elseif left < .1 then "$danger" elseif left < .35 then "$warning" else "$success"
end

function M.percent(left)
	if not left then return "" end
	if left > 0 and left < .01 then return "<1%" end
	return tostring(math.floor(left * 100 + 0.00001)) .. "%"
end

function M.request(j, route)
	return {
		account = route.account, provider = route.provider, api_method = route.api_method,
		model = route.model, observed_model = (if not j.session_id then j.pending_model else nil) or j.model,
	}
end

function M.state(j)
	local pin = j.route_pin
	local requested = if pin then pin.account else j.pending_account
	local name = M.short(requested or j.serving_account or j.account)
	if pin and pin.scope == "server" then return "Server pin · " .. name end
	if requested then return "Pinned · " .. name end
	local decision = j.route_decision or {}
	if decision.pending then return "Next · " .. M.short(decision.pending) end
	return if name == "" then "Auto" else "Auto · " .. name
end

local function amount(v)
	return (string.format("%.2f", v):gsub("%.?0+$", ""))
end

local function units(meter, n)
	if meter.unit == "usd" then return "$" .. amount(n) end
	return amount(n) .. (if meter.unit == "percent" then "%" else "")
end

local function balance(meter)
	local left, cap = M.left(meter), M.cap(meter)
	if meter.unlimited then return "Unlimited" end
	if meter.balance then return units(meter, meter.balance) .. " left" .. (if cap then " / " .. units(meter, cap) else "") end
	if not left then return if cap then units(meter, cap) .. " limit" elseif meter.used then units(meter, meter.used) .. " used" else "—" end
	if meter.unit == "percent" then return M.percent(left) .. " left" end
	return units(meter, math.max(0, cap - meter.used)) .. " left / " .. units(meter, cap)
end

local function date(at)
	local ok, value = pcall(os.date, "%b %d %H:%M", at)
	return if ok and value then value else "unknown"
end

local function window(meter)
	local left = M.left(meter)
	local period = ({ month = "Monthly", ["1w"] = "Weekly" })[meter.window] or meter.window
	if period == "Balance" and meter.unit == "credits" then period = "Credits"
	elseif meter.unit == "credits" or meter.unit == "tokens" then period ..= " · " .. meter.unit end
	local label = M.mask(if meter.model_class then period .. " · " .. meter.model_class else period)
	local note = {}
	if meter.used and (left or meter.unlimited or meter.balance) then table.insert(note, units(meter, meter.used) .. " used") end
	if meter.bonus then table.insert(note, units(meter, meter.bonus) .. " bonus") end
	if meter.resets_at then table.insert(note, (if meter.estimated then "reset ≈ " else "reset ") .. date(meter.resets_at)) end
	return ui.column { w_full = true, gap = "$zeron.space.hair", py = "$zeron.space.hair",
		ui.row { w_full = true, items = "center", gap = "$space.2", flex_wrap = true,
			ui.text { label, color = "$text.primary", text_size = "$font.size.sm", wrap = true },
			if #note > 0 then ui.text { table.concat(note, " · "), color = "$text.secondary", text_size = "$font.size.xs", wrap = true } else nil,
			ui.div { grow = 1 },
			ui.text { balance(meter), tabular = true, color = if left then M.tone(left) else "$text.primary", text_size = "$font.size.sm", weight = "$font.weight.medium" },
		},
		if left then ds.ProgressBar { label = label .. " left", value = function() return left end, w_full = true,
			tone = if left < .1 then "danger" elseif left < .35 then "warning" else "success" } else nil,
	}
end

function M.note(a)
	local report = a.report or {}
	local parts = {}
	if report.plan then table.insert(parts, report.plan) end
	if report.error then table.insert(parts, if a.windows then "Refresh failed · cached limits" else "Refresh failed")
	elseif report.exhausted then table.insert(parts, "Limit reached") end
	if report.banked then
		local saved = tostring(report.banked) .. (if report.banked == 1 then " saved reset" else " saved resets")
		if report.usable then saved ..= " · " .. tostring(report.usable) .. " usable" end
		if report.cached then saved ..= " (cached)" end
		if report.next_at then saved ..= " · next " .. date(report.next_at) end
		if report.expires_at then saved ..= " · expire " .. date(report.expires_at) end
		table.insert(parts, saved)
	end
	if a.policy then table.insert(parts, a.policy) end
	if not a.windows and not report.error then table.insert(parts, if a.reason and not a.offered and not a.login then "No limits reported" else "Quota unknown") end
	return table.concat(parts, " · ")
end

function M.meters(row)
	return ui.each(ui.computed(function()
		local item = row()
		return if item then item.windows or {} else {}
	end), window, { w_full = true, key = function(v, i)
		return table.concat({ tostring(i), v.window, v.unit or "", v.model_class or "", tostring(v.used),
			tostring(v.limit), tostring(v.resets_at), tostring(v.balance), tostring(v.unlimited), tostring(v.bonus), tostring(v.estimated) }, "/")
	end })
end

-- Keep meters at full contrast even if routing to this account is disabled.
function M.card(row, heading)
	local function notes()
		local a = row()
		return if a then M.note(a) else ""
	end
	return ui.column { w_full = true, rounded = "$radius.md", bg = function()
			local a = row() or {}
			return if a.active then "$zeron.tone.success.wash" elseif a.pinned then "$zeron.tone.accent.wash" else "$zeron.secondary.bg"
		end,
		heading,
		ui.column { w_full = true, px = "$space.3", pb = "$space.2", gap = "$space.1",
			M.meters(row),
			ui.show(function() return notes() ~= "" end, function()
				return ui.text { notes, color = "$text.secondary", text_size = "$font.size.sm", wrap = true, w_full = true }
			end),
		},
	}
end

function M.refresh(c, id)
	local function loading() return c.j().account_usage_loading == true end
	return ui.show(function() return c.j().account_usage_available == true end, function()
		return ui.column { w_full = true, ui.div { w_full = true, h = 1, bg = "$border.subtle" },
			ui.row { w_full = true, p = "$space.1", gap = "$space.2", items = "center", justify = "end",
				ui.text { function() return c.j().account_usage_error or "" end,
					grow = 1, min_w = 0, wrap = true, text_size = "$font.size.sm", color = "$warning" },
				ds.Button {
					id = id, label = "Refresh from providers",
					size = "sm", tone = "ghost", disabled = loading,
					on_click = function()
						if not loading() and c.j().account_usage_available then c.cmd("refresh_account_usage") end
					end,
					ds.Icon { name = "refresh", size = 14 },
					ui.text { function() return if loading() then "Refreshing…" else "Refresh from providers" end },
				},
			},
		}
	end)
end

return M
