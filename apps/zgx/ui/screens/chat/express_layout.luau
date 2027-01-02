-- Layout shared by applets and Ask forms. Only these tokens affect ZGX styles.
local M = {}
local spacing = { none = 0, xs = "$space.1", sm = "$space.2", md = "$space.3", lg = "$space.4", xl = "$space.6" }
local align = { start = "start", center = "center", ["end"] = "end", stretch = "stretch", between = "center" }

function M.stack(node, children)
	local gap = spacing[node.gap] or spacing.sm
	local pad = spacing[node.padding] or 0
	if node.axis ~= "horizontal" then
		return ui.column {
			w_full = true, min_w = 0, gap = gap, p = pad,
			items = if node.align == "center" or node.align == "end" then node.align else "stretch",
			children,
		}
	end
	local cells = {}
	for i, child in ipairs(children) do
		local kind = node.children and node.children[i] and node.children[i].kind
		-- Give editors and multi-line sections room without stretching the
		-- adjacent button. A smaller viewport naturally wraps to a new line.
		if kind == "input" or kind == "select" or kind == "stack" or kind == "card" or kind == "progress" then
			cells[i] = ui.column { min_w = 0, grow = 1, basis = if kind == "input" then 210 else 150, child }
		else
			cells[i] = child
		end
	end
	return ui.row {
		w_full = true, min_w = 0, gap = gap, p = pad, flex_wrap = true,
		items = align[node.align] or "start", justify = if node.align == "between" then "between" else "start",
		cells,
	}
end

function M.grid(node, children)
	local width = math.clamp(node.min_column_width or 160, 48, 640)
	local gap = spacing[node.gap] or spacing.sm
	local points = if gap == 0 then 0 else ui.theme.get(string.sub(gap, 2))
	local box = ui.ref()
	local cells = {}
	for i, child in ipairs(children) do
		cells[i] = ui.column { min_w = 0, child }
	end
	return ui.grid {
		ref = box, w_full = true, min_w = 0, gap = gap,
		cols = function()
			local count = math.floor(((box.width or 0) + points) / (width + points))
			return math.max(1, math.min(count, #cells))
		end,
		cells,
	}
end

function M.scroll(node, children)
	return ui.scroll {
		w_full = true, min_w = 0, max_h = math.clamp(node.max_height or 224, 40, 480),
		ui.column { w_full = true, gap = "$space.2", children },
	}
end

function M.list(_, children)
	return ui.column { w_full = true, min_w = 0, gap = "$zeron.space.hair", children }
end

return M
