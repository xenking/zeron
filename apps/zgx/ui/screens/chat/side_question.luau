-- Only the active parent gets this inline card. Its text field never writes
-- through to the main composer's draft or queue.
local ds = require("@ds")
local Resize = require("@ds/resize_edge")
local voice = require("@app/screens/chat/feedback_voice")

return ui.component(function(p)
    local function card()
        local s = p.state:get()
        return s.j and s.j.online and not s.j.read_only and not s.managed and s.j.side or nil
    end
    local function scope()
        local c = card()
        return c and p.state:get().token .. "/" .. c.id or nil
    end
    return ui.column { w_full=true,
        ui.presence(scope,function(key)
            local current = card()
            local id = current.id
            local body = ui.use_state("")
            local writing = ui.use_state(false)
            local offset = ui.use_state(0)
            local promoting = ui.use_state(false)
            local function ready()
                return scope()==key and not card().running
            end
            local function act(action,args)
                if not ready() then return end
                local data = args or {}
                data.id, data.action = id, action
                p.command("side",data)
            end
            local function follow()
                if not ready() or voice.pending("side-"..id) or not string.find(body:peek(),"%S") then return end
                act("follow",{turn=#card().turns,text=body:peek()})
            end
            local last = #current.turns
            ui.effect(function()
                if scope()~=key then return end
                local c=card()
                if #c.turns>last then
                    last=#c.turns
                    require("@app/screens/chat/feedback_media").discard(p.state:peek().token,"side",id)
                    body:set("")
                    offset:set(1000000)
                    writing:set(false)
                end
                if promoting:get() and c.promoted then
                    promoting:set(false)
                    p.open(id)
                end
            end)
            local function turns()
                local c=card()
                return if c and scope()==key then c.turns or {} else {}
            end
            local function answer()
                local t=turns()
                return if #t>0 then t[#t].answer else ""
            end
            local history = ui.ref()
            local edge = Resize.new {
                id="side-resize", label="Resize side question", min=76,
                initial=function() return 172 end, max=function() return Resize.maxHeight(100) end,
                content=function() return history.height or 0 end,
            }
            return ui.column {id="side-card",relative=true,w_full=true,px="$space.4",pt="$space.3",gap="$space.2",
                ui.row {w_full=true,items="center",gap="$space.1",
                    ds.Text {"Side question",style="caption",tone="secondary",grow=1},
                    ds.Button {"History",id="side-history",size="sm",tone="ghost",on_click=function()
                        if scope()==key then p.show("Topics") end
                    end},
                    ds.IconButton {icon="copy",label="Copy answer",size="sm",tone="quiet",
                        disabled=function()return answer()=="" end,on_click=function()
                            if scope()==key then ui.clipboard.write(answer()) end
                        end},
                    ds.IconButton {id="side-dismiss",icon="close",label="Dismiss side question",size="sm",tone="quiet",
                        disabled=function()return not ready() end,on_click=function()act("dismiss")end},
                },
                ui.scroll {id="side-scroll",w_full=true,max_h=edge.limit,offset=offset,
                  ui.column {ref=history,w_full=true,shrink=0,
                    ui.each(ui.computed(turns),function(_,_,now)
                        return ui.column {w_full=true,gap="$space.1",
                            ds.Text {function()return now:get().question end,style="body",weight="$font.weight.semibold",w_full=true,wrap=true,selectable=true},
                            ds.Text {function()return now:get().answer end,style="body",w_full=true,wrap=true,selectable=true}}
                    end,{w_full=true,gap="$space.2"})}},
                ui.show(function()local c=card() return c and (c.error or c.running) end,function()
                    return ds.Text {function()local c=card() return c and (c.error or "Answering…") or "" end,
                        style="caption",tone="secondary",wrap=true}
                end),
                ui.show(function()return ready() and not card().unconfirmed end,function()
                    return ui.show(writing,function()
                        return ui.row {w_full=true,items="center",gap="$space.2",
                            voice.field({input_id="side-question",reply={scope="side",key=id,button="side-attach"},name="Follow-up",placeholder="Ask a follow-up",
                                grow=1,value=body,size="sm",autofocus=true,on_key=function(e)
                                    if e.key=="Enter" and not e.shift then follow() return true end
                                    if e.key=="Escape" then writing:set(false) return true end
                                    return false
                                end},"side-"..id,false),
                            ds.Button {"Send",id="side-send",size="sm",tone="secondary",on_click=follow,
                                disabled=function() return voice.pending("side-"..id) end},
                            ds.Button {"Cancel",size="sm",tone="ghost",on_click=function()writing:set(false)end}}
                    end,function()
                        return ui.row {w_full=true,items="center",gap="$space.2",
                            ds.Button {"Follow-up",id="side-follow",size="sm",tone="secondary",on_click=function()
                                if ready() then writing:set(true) end
                            end},
                            ds.Button {"Open in sidechat",id="side-promote",size="sm",tone="ghost",on_click=function()
                                if not ready() then return end
                                if card().promoted then p.open(id) else promoting:set(true) act("promote") end
                            end}}
                    end)
                end),
                ui.div {w_full=true,h=1,bg="$zeron.composer.edge"},
                edge.handle}
        end),
    }
end)
