local ds = require("@ds")
local Usage = require("@ds/context_usage")
local Menu = require("@ds/menu")

return function(c, chip)
	local function usage()
		local j = c.j()
		return { tokens = j.prompt_tokens, window = j.budget }
	end
	local function fraction() return Usage.fraction(usage()) end
	local function measured() return c.has("session_context_breakdown") end
	local function details()
		local d = c.j().details
		return if type(d) == "table" then d else {}
	end
	local function threshold()
		local d = details()
		return d.effective_threshold or (d.meter or {}).compaction_threshold_tokens
	end
	local function can_edit()
		return c.j().session_id ~= nil and not c.j().running and c.active()
	end
	local function hint()
		local f = fraction()
		return if f then "Context window · " .. math.floor(f * 100 + 0.5) .. "%" else "Context window"
	end
	return ui.show(function()
		local j = c.j()
		return measured() or j.prompt_tokens ~= nil or j.budget ~= nil
	end, function()
		local open = ui.use_state(false)
		local preview = ui.use_state(false)
		local function confirmation()
			local d = details()
			return if preview:get() and d.kind == "preview" then d.confirmation else nil
		end
		local function refresh()
			preview:set(false)
			if measured() then c.cmd("details", { panel = "context" }) end
		end
		local function change()
			local budget = c.j().budget
			if not can_edit() or not measured() or not threshold() or not budget or budget < 1 then return nil end
			return tostring(threshold()) .. "/" .. budget
		end
		local function scale()
			local limit, budget = threshold(), c.j().budget
			local value = ui.use_state(math.clamp(100 * limit / budget, 1, 100))
			local dirty = ui.use_state(false)
			local function tokens() return math.floor(budget * value:get() / 100 + 0.5) end
			return ui.column { w_full = true,
				ui.row { items = "center", w_full = true,
					ds.Text { "Auto-compact at", style = "caption", tone = "secondary", grow = 1 },
					ds.Text { function() return Usage.grouped(if dirty:get() then tokens() else limit) end, style = "caption" },
				},
				ds.Slider { label = "Compaction threshold", value = value, min = 1, max = 100, step = 1, w_full = true,
					on_change = function() dirty:set(true) end },
				ui.show(dirty, function()
					return ds.Button { "Apply threshold", size = "xs", tone = "secondary", on_click = function()
						if can_edit() and measured() and threshold() == limit and c.j().budget == budget then
							c.cmd("threshold", { tokens = tokens() })
							dirty:set(false)
						end
					end }
				end),
			}
		end
		local function cleanup()
			local d = details()
			local text = if d.kind == "preview" and d.cache_at_risk then " · May invalidate the prompt cache" else ""
			if d.kind == "no_change" then return "No tool outputs to clean up" end
			return if d.stats then Usage.grouped(d.stats.estimated_tokens_saved or 0)
				.. (if d.kind == "preview" then " tokens could be released" else " tokens saved") .. text else ""
		end
		local function build()
			return ui.scroll { w_full = true, max_h = 400, p = "$space.3",
				ui.column { w_full = true, gap = "$space.2",
					ds.Text { hint, weight = "$font.weight.semibold" },
					ds.Text { function() return (Usage.lines(usage())) end, style = "caption", tone = "secondary" },
					ui.show(function() return fraction() ~= nil end, ds.ProgressBar { value = fraction, size = "thin", w_full = true, label = "Context used" }),
					ui.each(ui.computed(function() return details().categories or {} end), function(row, _, now)
						local label = string.gsub(row.kind, "_", " ")
						return ui.row { w_full = true, items = "center",
							ds.Text { string.upper(string.sub(label, 1, 1)) .. string.sub(label, 2), style = "caption", tone = "secondary", grow = 1 },
							ds.Text { function() return Usage.grouped(now:get().tokens) end, style = "caption" },
						}
					end, { key = function(row) return row.kind end, w_full = true, gap = "$space.1" }),
					ui.presence(change, scale),
					ui.show(function() return cleanup() ~= "" end, ds.Text { cleanup, style = "caption", wrap = true }),
					ui.row { w_full = true, items = "center", gap = "$space.1",
						ui.show(measured, ds.Button { id = "context-refresh", icon = true, size = "xs", tone = "ghost",
							label = "Remeasure", on_click = refresh, ds.Icon { name = "refresh", size = 14 } }),
						ui.show(function() return can_edit() and c.has("session_shake_tools") end, function()
							return ds.Button { function() return if confirmation() then "Apply cleanup" else "Shake tools" end,
								id = "context-shake", size = "xs", tone = "ghost", on_click = function()
									if not can_edit() or not c.has("session_shake_tools") then return end
									local token = confirmation()
									preview:set(token == nil)
									c.cmd("shake", { confirmation = token })
								end }
						end),
						ui.div { grow = 1 },
						ui.show(can_edit, ds.Button { "Compact now", id = "context-compact", size = "xs", tone = "secondary",
							on_click = function() if can_edit() then open:set(false) c.cmd("compact") end end }),
					},
				},
			}
		end
		return ui.popover(Menu.panel {
			open = open, w = 310, placement = c.place, build = build,
			anchor = chip("composer-context", hint, function()
				open:toggle()
				if open:peek() then refresh() end
			end, Usage.Ring { fraction = function() return fraction() or 0 end }),
		})
	end)
end
