local ds = require("@ds")
local Git = require("@ds/git")
local CodeEditor = require("@ds/code_editor")

return ui.component(function(props)
	local raw = props.raw
	if raw == "" then return ds.Text { "No changes in this comparison.", tone = "secondary" } end
	if #raw > 24000 or select(2, string.gsub(raw, "\n", "")) > 240 then
		return CodeEditor {
			value = ui.use_state(raw), label = "Unified diff", readonly = true, status = false,
			line_numbers = false, wrap = true, h_full = true, w_full = true,
		}
	end
	local rows, hunk = {}, {}
	local function flush()
		for _, line in Git.parse(hunk) do
			table.insert(rows, if line.kind == "hunk" then Git.hunk_row(line)
				else Git.DiffLine { line = line, narrow = true, wrap = true })
		end
		hunk = {}
	end
	for line in string.gmatch(raw, "[^\n]+") do
		if string.sub(line, 1, 5) == "diff " or string.sub(line, 1, 4) == "--- " then flush() end
		if #hunk > 0 or string.sub(line, 1, 3) == "@@ " then
			table.insert(hunk, line)
		elseif line ~= "" then
			table.insert(rows, ds.Text { line, style = "mono", tone = "secondary", w_full = true, wrap = true })
		end
	end
	flush()
	return ui.scroll { w_full = true, h_full = true, ui.column { w_full = true, table.unpack(rows) } }
end)
