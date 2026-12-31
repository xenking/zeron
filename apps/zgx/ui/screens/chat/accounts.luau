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
	if not j.online or j.running or (j.session_id and j.pending_model) then return false end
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

local function latest(windows)
	if not windows then return nil end
	local now, items = os.time(), {}
	for _, w in ipairs(windows) do
		if w.resets_at and w.resets_at > 0 and w.resets_at <= now then continue end
		table.insert(items, w)
	end
	return if #items == 0 then nil else items
end

function M.windows(j, id)
	local recent = latest((j.account_windows or {})[id])
	if recent then return recent end
	for _, group in ipairs((j.routing or {}).api_keys or {}) do
		for _, key in ipairs(group.keys or {}) do
			if key.account == id and latest(key.windows) then return latest(key.windows) end
		end
	end
	for _, a in ipairs((j.routing or {}).accounts or {}) do
		if a.id == id then return latest(a.windows) end
	end
	return nil
end

function M.cap(meter)
	return meter.limit or (if meter.unit == "percent" then 100 else nil)
end

function M.left(meter)
	local cap = M.cap(meter)
	if not cap or cap <= 0 or not meter.used then return nil end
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
	if pin and pin.scope == "server" then return "Server · " .. name end
	if requested then return name end
	local decision = j.route_decision or {}
	if decision.pending then return "Next · " .. M.short(decision.pending) end
	return if name == "" then "Auto" else "Auto · " .. name
end

local function amount(v)
	return (string.format("%.2f", v):gsub("%.?0+$", ""))
end

local function balance(meter)
	local left, cap = M.left(meter), M.cap(meter)
	local function units(n)
		if meter.unit == "usd" then return "$" .. amount(n) end
		return amount(n) .. (if meter.unit == "percent" then "%" else "")
	end
	if not left then return if meter.used then units(meter.used) .. " used" else "—" end
	if meter.unit == "percent" then return M.percent(left) .. " left" end
	return units(math.max(0, cap - meter.used)) .. " left / " .. units(cap)
end

local function window(meter)
	local left = M.left(meter)
	local period = if meter.window == "month" then "Month" else meter.window
	if meter.unit == "credits" or meter.unit == "tokens" then period ..= " · " .. meter.unit end
	local label = if meter.model_class then period .. " · " .. meter.model_class else period
	local reset
	if meter.resets_at then
		local ok, date = pcall(os.date, "%b %d %H:%M", meter.resets_at)
		if ok then reset = date end
	end
	return ui.row { w_full = true, py = 2, items = "center", gap = "$space.2",
		ui.text { label, max_w = 123, truncate = true, color = "$text.secondary", text_size = "$font.size.sm" },
		if left then ds.ProgressBar { label = label .. " left", value = function() return left end, grow = 1,
			tone = if left < .1 then "danger" elseif left < .35 then "warning" else "success" }
			else ui.div { grow = 1 },
		ui.text { balance(meter), color = M.tone(left), text_size = "$font.size.sm" },
		if reset then ui.text { "↻ " .. reset, color = "$text.tertiary", text_size = "$font.size.sm" } else nil,
	}
end

function M.meters(row)
	return ui.each(ui.computed(function()
		local item = row()
		return if item then item.windows or {} else {}
	end), window, { w_full = true, key = function(v, i)
		return table.concat({ tostring(i), v.window, v.unit or "", v.model_class or "", tostring(v.used),
			tostring(v.limit), tostring(v.resets_at) }, "/")
	end })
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
