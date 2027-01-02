-- The catalog carries the provider's estimated expiry. Never extrapolate it
-- from session activity, token counters or another tab using the same model.
local ds = require("@ds")

return function(c)
	local function expiry()
		local j = c.j()
		if not j.session_id or not j.model or j.running or j.pending_model then return nil end
		for _, s in ipairs(j.catalog or {}) do
			if s.id == j.session_id then
				if s.cache_model ~= j.model or not s.cache_expires_at_ms or not s.updated_at_ms then return nil end
				local rows = j.rows or {}
				for i = #rows, 1, -1 do
					local row = rows[i]
					if row.role == "user" or row.role == "assistant" then
						if not row.timestamp_ms or row.timestamp_ms > s.updated_at_ms then return nil end
						return math.ceil(s.cache_expires_at_ms / 1000)
					end
				end
				return nil
			end
		end
	end
	return ui.presence(expiry, function(until_sec)
		local remaining = ui.use_state(0)
		local cancel
		local function tick()
			local seconds = until_sec - os.time()
			remaining:set(math.max(0, math.ceil(seconds / 60)))
			if seconds > 0 then cancel = ui.after(((seconds - 1) % 60 + 1) * 1000, tick) end
		end
		tick()
		ui.on_cleanup(function() if cancel then cancel() end end)
		return ui.row { id = "context-cache", gap = 4, items = "center",
			ui.div { w = 5, h = 5, rounded = 3,
				bg = function() return if remaining:get() > 0 then "$success" else "$text.tertiary" end },
			ds.Text { function()
				return if remaining:get() > 0 then "Warm · ~" .. remaining:get() .. "m" else "Cold cache"
			end, style = "caption", tone = "secondary" },
		}
	end)
end
