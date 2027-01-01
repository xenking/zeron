local ds = require("@ds")
local Usage = require("@ds/context_usage")
local Menu = require("@ds/menu")
local Resize = require("@ds/resize_edge")
local Routes = require("@app/screens/chat/routes")
local Buckets = require("@app/screens/chat/context_buckets")
local Meter = require("@app/screens/chat/context_meter")
local Cache = require("@app/screens/chat/context_cache")

return function(c, chip)
	local function measured() return c.has("session_context_breakdown") end
	local function can_edit()
		local j = c.j()
		return j.session_id ~= nil and not j.running and not j.pending_model and c.active()
	end
	local function details()
		local d = c.j().details
		if type(d) ~= "table" or (d.session_id and d.session_id ~= c.j().session_id) then return {} end
		return d
	end
	return ui.show(function()
		local j = c.j()
		return measured() or j.prompt_tokens ~= nil or j.budget ~= nil or details().categories ~= nil
	end, function()
		local open = ui.use_state(false)
		local preview = ui.use_state(false)
		-- The session budget can be lower than the model window. The chip and
		-- the popup share the same denominator even after a threshold receipt.
		local last = ui.use_state(nil)
		local function fraction()
			local j, d, known = c.j(), details(), last:get()
			local m = d.meter or {}
			local window = if not d.model or d.model == j.model then m.model_window_tokens else nil
			if not window and known and known.model == j.model then window = known.window end
			return Usage.fraction { tokens = j.prompt_tokens or m.occupied_tokens, window = window or j.budget }
		end
		local function hint()
			local f = fraction()
			return if f then "Context window · " .. math.floor(f * 100 + 0.5) .. "%" else "Context window"
		end
		local function refresh()
			preview:set(false)
			if measured() then c.cmd("details", { panel = "context" }) end
		end
		require("@app/screens/chat/agent_menu").bind("Context", { open = open }, c.active, function()
			if not open:peek() then open:set(true) refresh() end
		end)
		local function confirmation()
			local d = details()
			return if preview:get() and d.kind == "preview" then d.confirmation else nil
		end
		local function cleanup()
			local d = details()
			if d.kind == "no_change" then return "No tool outputs to clean up" end
			if not d.stats or (d.kind ~= "applied" and not confirmation()) then return "" end
			local warning = if d.kind == "preview" and d.cache_at_risk then " · May invalidate the prompt cache" else ""
			return Usage.grouped(d.stats.estimated_tokens_saved or 0)
				.. (if d.kind == "preview" then " tokens could be released" else " tokens saved") .. warning
		end
		local function build()
			local body = ui.ref()
			local expanded = ui.use_state(false)
			-- Shake and threshold replies share the server's details slot. Keep
			-- this menu's breakdown in view while the matching receipt is shown.
			local snapshot = ui.use_state({})
			local model = c.j().model
			ui.effect(function()
				local d = details()
				if model ~= c.j().model then
					model = c.j().model
					snapshot:set({})
					preview:set(false)
				end
				if d.categories and (not d.model or not model or d.model == model) then
					snapshot:set(d)
					local window = (d.meter or {}).model_window_tokens
					if window then last:set({ model = model, window = window }) end
				elseif d.effective_threshold and snapshot:peek().effective_threshold ~= d.effective_threshold then
					snapshot:set_key({ "effective_threshold" }, d.effective_threshold)
				end
			end)
			local function data() return snapshot:get() end
			local function measurement()
				local d = details()
				local m = d.measurement or (data().action_forecast or {}).compact_measurement
				if not m or not m.before_tokens or not m.after_tokens then return "" end
				local change = m.after_tokens - m.before_tokens
				return (if d.measurement then "Last cleanup" else "Last compaction")
					.. "   " .. Usage.grouped(m.before_tokens) .. " → " .. Usage.grouped(m.after_tokens)
					.. "   (" .. (if change > 0 then "+" else "") .. change .. " tokens)"
			end
			local function usage()
				local j, d = c.j(), data()
				local m = d.meter or {}
				local window = m.model_window_tokens or m.effective_budget_tokens or d.limit_tokens or j.budget
				if window and window < 1 then window = nil end
				local cap = if window then math.min(window, m.effective_budget_tokens or d.limit_tokens or j.budget or window) else nil
				local threshold = d.effective_threshold or m.compaction_threshold_tokens
				if threshold and threshold < 1 then threshold = nil end
				local editable = can_edit() and measured() and cap ~= nil and cap > 0 and threshold ~= nil
					and threshold <= cap and (not m.state or m.state == "live")
					and (not m.compaction_mode or m.compaction_mode == "reactive") and not confirmation()
				return { tokens = j.prompt_tokens or m.occupied_tokens or d.total_tokens, window = window,
					cap = cap, threshold = threshold, editable = editable, estimated = d.estimated }
			end
			local function available(which)
				local forecast = data().action_forecast or {}
				local status = forecast[which .. "_status"]
				return can_edit() and status ~= "unsupported" and status ~= "no_eligible" and status ~= "busy"
					and (forecast[which] or {}).kind ~= "no_change"
			end
			local function shake()
				if not available("shake") or not c.has("session_shake_tools") then return end
				local token = confirmation()
				preview:set(token == nil)
				c.cmd("shake", { confirmation = token })
			end
			local edge = Resize.new {
				id = "context-resize", label = "Resize context", min = 46,
				initial = function() return 300 end, max = function() return Resize.maxHeight(190) end,
				content = function() return body.height or 0 end,
				enabled = function() return expanded:get() end,
				lower = function() return c.place.side == "bottom" end,
			}
			local bar, list = Buckets(data, function() return c.j().budget end, usage)
			return ui.column { id = "context-window", w_full = true, relative = true,
				ui.column { shrink = 0, w_full = true, p = 11, gap = 4,
					ui.row { items = "center", w_full = true, gap = 6,
						ds.Text { "Context window", weight = "$font.weight.semibold" },
						ui.div { grow = 1 },
						ds.Text { function()
							local name = data().model or c.j().model
							return if name then Routes.model_label(name) else ""
						end, style = "caption", tone = "secondary", truncate = true, min_w = 0 },
						ui.show(measured, ds.Button { id = "context-refresh", icon = true, size = "xs", tone = "ghost",
							label = "Remeasure", on_click = refresh, ds.Icon { name = "refresh", size = 14 } }),
					},
					Meter(c, open, usage, bar),
					ui.show(function() return #(data().categories or {}) > 0 end, function()
						return ui.column { w_full = true, gap = 2,
							ui.button { id = "context-breakdown", label = "Breakdown", w_full = true, h = 25,
								px = 3, py = 0, items = "center", gap = 5, expanded = expanded,
								bg = "#00000000", hover = { bg = "$hover" }, cursor = "pointer", rounded = "$radius.sm",
								on_click = function() expanded:toggle() end,
								ds.Icon { name = function() return if expanded:get() then "alt-arrow-down" else "alt-arrow-right" end,
									size = 12, color = "$text.secondary" },
								ds.Text { "Breakdown", style = "caption", weight = "$font.weight.medium" },
								ui.div { grow = 1 },
								Cache(c),
							},
							ui.show(expanded, function()
								return ui.scroll { id = "context-scroll", w_full = true, max_h = edge.limit,
									ui.column { ref = body, shrink = 0, w_full = true, list,
										ui.show(function() return measurement() ~= "" end, function()
											return ds.Text { measurement, style = "caption", tone = "secondary", wrap = true }
										end) },
								}
							end),
						}
					end),
					ui.show(function() return cleanup() ~= "" end, function()
						return ui.row { w_full = true, items = "center", gap = 4,
							ds.Text { cleanup, style = "caption", wrap = true, grow = 1, min_w = 0 },
							ui.show(function() return confirmation() ~= nil end, ds.Button {
								id = "context-cancel", size = "xs", tone = "ghost", icon = true,
								label = "Cancel cleanup", on_click = function() preview:set(false) end,
								ds.Icon { name = "close", size = 13 } }),
						}
					end),
					ui.show(can_edit, ui.div { w_full = true, h = 1, bg = "$border" }),
					ui.show(can_edit, function()
						return ui.row { w_full = true, items = "center", gap = 8, pt = 5,
							ui.show(function() return c.has("session_shake_tools") end, function()
								return ds.Button { function() return if confirmation() then "Apply cleanup" else "Shake tools" end,
									id = "context-shake", size = "xs", h = 28, tone = "secondary", grow = 1, basis = 0,
									disabled = function() return not available("shake") end, on_click = shake }
							end),
							ds.Button { "Compact now", id = "context-compact", size = "xs", h = 28, tone = "primary", grow = 1, basis = 0,
								disabled = function() return not available("compact") end,
								on_click = function() if available("compact") then open:set(false) c.cmd("compact") end end },
						}
					end),
				},
				edge.handle,
			}
		end
		return ui.popover(Menu.panel {
			open = open, w = 320, placement = c.place, build = build,
			anchor = chip("composer-context", hint, function()
				open:toggle()
				if open:peek() then refresh() end
			end, Usage.Ring { fraction = function() return fraction() or 0 end }),
		})
	end)
end
