-- An option can carry Markdown in its description. Only its reader gets the
-- extra width; the conversation and the user's width setting never change.
local Markdown = require("@ds/markdown")
local ReplyImages = require("@app/screens/chat/reply_images")
local M = { expanded = ui.state("jcode.ask.details", false) }

function M.rich(q)
    for _, option in ipairs(q.options) do
        local text = option.description or ""
        if (utf8.len(text) or #text) > 150 or string.find(text, "\n", 1, true)
            or string.find(text, "![", 1, true) then return true end
    end
    return false
end

-- Pull out only a short, plain opening paragraph. Leave formatted text,
-- headings, tables and code intact for the native Markdown parser.
function M.description(text)
    local first, rest = string.match(text or "", "^([^\r\n]+)\r?\n%s*\n(.+)$")
    if first and (utf8.len(first) or #first) <= 60 and not string.find(first, "[*_`#~!%[%]|<>]") then
        return first, rest
    end
    return nil, text
end

-- A worker can ask in its parent's chat. Never resolve the worker's relative
-- paths against the parent, including if the image read waited in a queue.
function M.reader(c, d, live)
    local function session()
        local s = c.state:get()
        if not live() or not s.j.local_owner or not d.source or not d.owner
            or d.owner ~= s.j.session_id or d.source ~= s.token then return nil end
        return { id = d.owner, device = d.source, cwd = s.j.working_dir }
    end
    local pictures = ReplyImages.for_session(session, function(target, path)
        if session() then return ReplyImages.read(target, path) end
        return nil
    end)
    return function(text, id)
        return Markdown { text = text, breaks = true, small = true, static_links = true,
            pictures = pictures, group = "ask/" .. d.stamp .. "/" .. id }
    end
end

return M
