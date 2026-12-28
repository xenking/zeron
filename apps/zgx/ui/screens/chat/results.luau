-- Compact summaries always come from the selected Harness row. Never parse
-- tool output into executable commands or local file paths.
local ds = require("@ds")
local M = {}

local function text(value)
    return ds.Text {value, style="caption", tone="secondary", wrap=true, w_full=true, selectable=true}
end
local function calls(row)
    local data = row.detail or {}
    return data.receipts or data.tool or {}
end

function M.summary(row)
    local d = row.detail or {}
    local tool = d.tool or {}
    local info = calls(row)
    local steps = info.codemode_calls or {}
    local failures, running = 0, 0
    for _, step in ipairs(steps) do
        if step.status == "error" or step.status == "interrupted" then failures += 1 end
        if step.status == "running" then running += 1 end
    end
    local title = d.name or tool.name or "Tool"
    local intent = if type(tool.input) == "table" then tool.input.intent else nil
    if type(intent) == "string" then title ..= " · " .. intent end
    local count = #steps + (info.codemode_calls_omitted or 0)
    if count > 0 then title ..= " · " .. count .. (if count == 1 then " call" else " calls") end
    if failures > 0 then title ..= " · " .. failures .. " failed"
    elseif tool.is_error or d.failed or info.codemode_status == "error" then title ..= " · failed" end
    if running > 0 then title ..= " · " .. running .. " running" end
    if tool.duration_ms then title ..= " · " .. tostring(tool.duration_ms) .. " ms" end
    return title
end

function M.detail(c, now, formatted)
    local open = ui.use_state(false)
    local function tool() return now:get().role == "tool" end
    return ui.column {w_full=true, gap=5,
        ui.show(tool, function()
            return ui.column {w_full=true, gap=4,
                text(function() return M.summary(now:get()) end),
                c.button(function() return if open:get() then "Collapse" else "Show result" end,
                    function() open:set(not open:peek()) end),
            }
        end),
        ui.show(function() return not tool() or open:get() end, function()
            return ui.column {w_full=true, gap=6,
                ui.each(ui.computed(function() return calls(now:get()).codemode_calls or {} end), function(_, index, item)
                    return text(function()
                        local x = item:get()
                        local goal = x.intent or (x.subject or {}).value or x.target or x.action
                        return tostring(index) .. ". " .. x.tool .. (if goal then " · " .. goal else "")
                            .. " · " .. x.status .. " · " .. tostring(x.duration_ms) .. " ms"
                            .. (if x.diagnostic then " · " .. x.diagnostic else "")
                    end)
                end, {w_full=true}),
                text(function() return now:get().text end),
                text(function()
                    local d = now:get().detail or {}
                    local input = (d.tool or {}).input or d.input
                    if not tool() then return formatted(d, 0) end
                    return (if input then "Arguments\n" .. formatted(input,0) else "")
                        .. (if d.tokens then "\nTokens\n" .. formatted(d.tokens,0) else "")
                end),
                c.button("Copy result", function() ui.clipboard.write(now:peek().text) end),
            }
        end),
    }
end

function M.tasks(c)
    return ui.each(ui.computed(function()return (c.j().background or {}).tasks or {} end),function(task, _, current)
        return ui.column {w_full=true, gap=4,
            text(function()
                local t=current:get()
                return t.label .. " · " .. t.status .. (if t.exit_code then " · exit " .. t.exit_code else "")
                    .. (if t.duration_secs then " · " .. string.format("%.1fs",t.duration_secs) else "")
            end),
            ui.show(function()return not c.state:get().managed and not c.j().read_only and c.has("background_tasks_v1") end,function()
                return c.button("View task output", function()c.cmd("task_output", {task_id=task.task_id})end)
            end),
            text(function()
                local o=(c.j().background or {}).output
                if not o or o.task_id ~= task.task_id then return "" end
                return (if o.truncated then "Latest output only\n" else "") .. o.tail
            end)
        }
    end, {key=function(x)return c.state:get().token .. "/" .. x.task_id end, w_full=true})
end
return M
