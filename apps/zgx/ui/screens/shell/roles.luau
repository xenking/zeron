-- Only use a server-supplied agent label or a seat matched by the host.
local M = {}
local roles = {
    reviewer = { name = "Reviewer", icon = "eye", dark = "#c6abff", light = "#7544ad" },
    developer = { name = "Developer", icon = "file-code", dark = "#8fc8ff", light = "#26639c" },
    operator = { name = "Operator", icon = "routing", dark = "#73d7bc", light = "#16755e" },
    qa = { name = "QA", icon = "check-circle", dark = "#ffbd8b", light = "#a75316" },
}
local aliases = { advisor = "reviewer", builder = "developer", quality = "qa" }
local working = { working = true, running = true, generating = true, processing = true, streaming = true, thinking = true }
local requests = {
    waiting = true, needs_input = true, input = true, approval = true, needs_approval = true,
    waiting_for_input = true, waiting_for_approval = true, waiting_for_user = true,
    awaiting_input = true, awaiting_approval = true,
}

function M.needs_reply(value)
    -- Workers can also be waiting for dependencies or egress.
    return requests[value] == true
end
function M.working(value)
    return working[value] == true
end

function M.for_session(state, id, agent_label, parent_id, title)
    local seat = state and state.seat_by_session and state.seat_by_session[id]
    local label = (seat and seat.role) or agent_label
    local key = string.lower(label or "")
    local known = roles[aliases[key] or key]
    if known then
        label = known.name
    elseif label and string.match(label, "^[a-z]+$") then
        label = string.upper(string.sub(label, 1, 1)) .. string.sub(label, 2)
    end
    -- Jcode sometimes supplies a task label as the only available title.
    if not label or label == "" or (not seat and label == title) then
        if not parent_id or parent_id == "" then return nil end
        label = "Subagent"
    end
    if known then
        return { name = label, icon = known.icon, color = if ui.theme.kind() == "dark" then known.dark else known.light }
    end
    return { name = label, icon = "users-group-rounded", color = "$zeron.status.working" }
end

return M
