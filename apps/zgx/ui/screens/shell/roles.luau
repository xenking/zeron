-- Presentation only. Use role metadata from the current host, never infer a seat
-- from a task title, parent, or another tab's connection.
local session_icons = require("@app/screens/shell/session_icons")
local M = {}
local roles = {
    reviewer = { name = "Reviewer", icon = "eye", hue = "violet" },
    developer = { name = "Developer", icon = "file-code", hue = "blue" },
    operator = { name = "Operator", icon = "routing", hue = "teal" },
    qa = { name = "QA", icon = "check-circle", hue = "orange" },
    ["qa.verify"] = { name = "QA Verifier", icon = "shield-check", hue = "orange" },
    ["press.editor"] = { name = "Press Editor", icon = "pen-new-square", hue = "rose" },
    orchestrator = { name = "Orchestrator", icon = "star", hue = "yellow" },
    designer = { name = "Designer", icon = "palette", hue = "purple" },
    planner = { name = "Planner", icon = "checklist", hue = "cyan" },
    researcher = { name = "Researcher", icon = "search", hue = "sky" },
}
local aliases = {
    advisor = "reviewer", builder = "developer", quality = "qa",
    ["orch.lead"] = "orchestrator", coordinator = "orchestrator",
    ["orch.advisor"] = "reviewer", ["dev.build"] = "developer", ["dev.driver"] = "developer", ["dev.design"] = "designer",
    ["dev.review"] = "reviewer", ["dev.qa"] = "qa", verifier = "qa.verify",
    ["research.analyst"] = "researcher",
}
local accents = { roles.developer, roles.qa, roles.reviewer, roles.planner, roles.operator,
    roles.orchestrator, roles["press.editor"] }

local function color(style)
    local step = if ui.theme.kind() == "dark" then "300" else "700"
    return `$palette.{style.hue}.{step}`
end

-- Jcode's swarm_agent_color hashes the memorable name, independent of the
-- restart suffix and status. Split the FNV prime so Luau retains all 32 bits.
local function accent(name)
    local key = string.lower(name)
    local hash = 0x811c9dc5
    for i = 1, #key do
        hash = bit32.bxor(hash, string.byte(key, i))
        hash = (bit32.lshift(hash, 24) + hash * 403) % 0x100000000
    end
    return color(accents[hash % #accents + 1])
end

local function display_name(label)
    if not string.match(label, "^[%l%d._-]+$") then return label end
    local words = string.gsub(label, "[._-]+", " ")
    return (string.gsub(words, "%w+", function(word)
        if word == "qa" or word == "sre" or word == "ui" then return string.upper(word) end
        return string.upper(string.sub(word, 1, 1)) .. string.sub(word, 2)
    end))
end

local function worker_name(id)
    -- Desktop strips a remote address before reading session_<name>_<timestamp>.
    local source = string.match(id, "^%a+://[^/]+/([^/]+)$") or id
    local name = string.match(source, "^session_([%a][%w-]*)_%d")
    if name then return (string.gsub(name, "^exec%-", "")) end
end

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

-- A collapsed group can surface a child's live card only where the
-- desktop routes answers. Catalog-only worker states stay on their owner.
function M.tab_status(tab, own)
    if not tab then return own end
    local direct = string.lower(tab.session_status or "")
    if own == "input" or M.needs_reply(direct)
        or ((tab.waiting or 0) > 0 and tab.decision_routed ~= false) then
        return "input"
    end
    return own or (if tab.running or M.working(direct) then "working" else nil)
end

function M.for_session(state, id, agent_label, parent_id, title)
    local seat = state and state.seat_by_session and state.seat_by_session[id]
    local label = string.match((seat and seat.role) or agent_label or "", "^%s*(.-)%s*$")
    -- OpenRig sends logical pod.member IDs and canonical pod-member@rig addresses.
    local local_name = string.match(label, "^([%w_.-]+)@[%w_.@-]+$") or label
    local key = string.gsub(string.lower(local_name), "[-_]", ".")
    key = string.gsub(key, "%.agent$", "")
    local review = string.match(key, "^review%.r(%d+)$")
    if review then
        return { name = "Reviewer " .. review, icon = roles.reviewer.icon, color = color(roles.reviewer), label = label }
    end
    local known = roles[aliases[key] or key]
    if known then
        return { name = known.name, icon = known.icon, color = color(known), label = label }
    end
    local child = parent_id and parent_id ~= ""
    local name = child and worker_name(id)
    -- A restored task's agent_label can be its only title. Do not print the
    -- task a second time or use it as a worker's identity.
    if label ~= "" and (seat or (label ~= title and key ~= "subagent" and key ~= "worker")) then
        return { name = display_name(local_name), icon = "bot", color = accent(local_name), label = label,
            emoji = name and session_icons[name] }
    end
    if child then
        return { name = if name then display_name(name) else "Worker", icon = "bot",
            emoji = name and session_icons[name], color = accent(name or id) }
    end
end

function M.sidebar_title(title, id, role, seat)
    if not role then return title end
    if title == id or title == "" or title == role.label then return role.name end
    if seat and seat.seat and seat.role then
        -- SessionRole::chat_name can supply "Pod.member · pod-member@rig"
        -- in place of a missing title. Keep the rig above its formatted role.
        local rig = string.match(seat.seat, "@(.+)$")
        local prefix, suffix = string.match(title, "^(.+) · (.+)$")
        if title == seat.seat or (prefix and string.lower(prefix) == string.lower(seat.role)
            and (suffix == seat.seat or suffix == rig)) then
            return rig or role.name
        end
    end
    return title
end

-- A managed tab may be absent from the active session catalog. Only the
-- host can bind it to a seat. Ordinary session IDs use Desktop's icon set.
function M.tab_role(tab)
    if not tab or not tab.here or not tab.session then return nil end
    local seat = tab.role
    return M.for_session(nil, tab.session, (seat and seat.role) or tab.agent_label, nil, tab.title)
end

function M.tab_emoji(id)
    local name = id and worker_name(id)
    return name and session_icons[name]
end

function M.tab_title(tab)
    local title = tab.title or ""
    if not tab.here then return title end
    if tab.online and tab.session and tab.full_title and tab.full_title ~= "" then return tab.full_title end
    if not tab.role then return title end
    local role = M.tab_role(tab)
    if not role then return title end
    if title == "Agent chat" then return role.name end
    local name = M.sidebar_title(title, tab.session, role, tab.role)
    return if name == title or name == role.name then name else role.name .. " · " .. name
end

return M
