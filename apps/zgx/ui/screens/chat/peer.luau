-- A live split with no keyboard focus. The shared composer follows focus.
local T = require("@ds/transcript")
local ds = require("@ds")
local shared = require("@app/screens/chat/shared")
local Chat = require("@app/screens/chat/jcode")
local state = ui.shared("astra", {})

return function(id)
    local function snapshot()
        return (state:get().peers or {})[id]
    end
    local messages = ui.computed(function()
        local peer = snapshot()
        if not peer or not peer.online then return {} end
        return (Chat.messages(peer.view,peer.token,peer.bookmark))
    end)
    local function transcript()
        local p=snapshot()
        local key=p and p.bookmark
        local place=if shared.shown:peek()==key then shared.anchor:peek() else shared.places:peek()[key]
        return T.Transcript {
            messages=messages,offset=ui.use_state(T.PAST_END),keep=ui.use_state(place),
            name="peer-"..id,side=32,was_at_end=place==nil,
            session=ui.computed(function()local peer=snapshot() return peer and peer.bookmark end),
        }
    end
    return ui.column {
        id="peer-"..id,w_full=true,h_full=true,min_h=0,pointer_events="none",
        require("@app/screens/chat/project_header")(id),
        ui.column {w_full=true,grow=1,min_h=0,relative=true,
            ui.show(function()local p=snapshot() return p and p.online end,transcript)},
        ui.show(function()local p=snapshot() return p and p.question~=nil end,function()
            return ui.column {mx="$space.4",mb="$space.4",px="$space.4",py="$space.3",rounded="$radius.lg",
                bg="$surface.overlay",border=1,border_color="$zeron.inset.edge",
                ds.Text {function()local p=snapshot() return p and p.question or "" end,truncate=true,style="body",weight="$font.weight.medium"}}
        end),
        ui.show(function()local p=snapshot() return p and p.text~="" end,function()
            return ui.column {mx="$space.4",mb="$space.4",px="$space.4",py="$space.3",rounded="$radius.lg",
                bg="$zeron.inset.active",border=1,border_color="$zeron.inset.edge",
                ds.Text {function()local p=snapshot() return p and p.text or "" end,truncate=true,style="body"}}
        end),
    }
end
