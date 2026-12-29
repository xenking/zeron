-- The compact meter and Context inspector render the same breakdown. Only
-- the leaves of the open branches contribute to the bar.
local ds = require("@ds")
local Usage = require("@ds/context_usage")
local colors = {
    conversation="#8B82D4", system_prompt="#919399", builtin_tools="#D26C83", skills_modes="#CA954B",
    dynamic_tools="#BB74B4", agents="#5985D5", snapcompact="#46A17D", unattributed="#978171",
    user_messages="#398EAF", tool_results="#A38BE2", reasoning="#71A1D8", assistant_text="#829ACA",
    tool_calls="#6476CF", reminders="#BD79BA", images="#A892BA", provider_native="#687093",
}
local tools = {"#A37FD8","#DB93D2","#7866AE","#6986C5","#CB83A0","#8EAFCB"}
local labels = {builtin_tools="Tool definitions",skills_modes="Skills & modes",dynamic_tools="MCP & dynamic tools"}

local function breakdown(d, open, budget)
    local legend, segments = {}, {}
    local total = 0
    local function add(id, label, tokens, color, depth, children, scale)
        local expandable = tokens and tokens>0 and children and #children>0
        local row = {id=id,label=label,tokens=tokens,color=color,depth=depth,
            expandable=expandable,open=expandable and open[id],weight=(tokens or 0)*scale}
        table.insert(legend,row)
        if not row.open then
            if row.weight>0 then table.insert(segments,row) end
            return
        end
        local sum = 0
        for _,child in ipairs(children) do sum += child.tokens end
        -- Independent estimates may overshoot their parent. Scale only the
        -- paint in that case and keep all server counts in the legend.
        local ratio = row.weight / math.max(tokens,sum)
        for i, child in ipairs(children) do
            local name = child.name or string.gsub(child.kind,"_"," ")
            if not child.name then name=string.upper(string.sub(name,1,1))..string.sub(name,2) end
            add(child.kind or "tool-"..i,name,child.tokens,colors[child.kind] or tools[1+(i-1)%#tools],
                depth+1,child.tools,ratio)
        end
        if sum<tokens then
            add(id.."-other","Other",tokens-sum,if depth==0 then "#747C9F" else "#AE91AC",depth+1,nil,ratio)
        end
    end
    for _,category in ipairs(d.categories or {}) do
        local kind = category.kind
        local name = string.gsub(kind,"_"," ")
        local label = labels[kind] or string.upper(string.sub(name,1,1))..string.sub(name,2)
        local children = if kind=="conversation" and d.conversation then d.conversation.parts else nil
        add(kind,label,category.tokens,colors[kind] or "#919399",0,children,1)
        total += category.tokens or 0
    end
    local meter = d.meter or {}
    local used = meter.occupied_tokens or d.total_tokens
    local limit = meter.effective_budget_tokens or d.limit_tokens or budget
    if limit and used and used>0 and limit>used and total>0 then
        table.insert(segments,{id="free",color="$border",weight=total*(limit-used)/used})
    end
    return {legend=legend,segments=segments}
end

return function(details, budget)
    local open = ui.use_state({})
    local model = ui.computed(function()return breakdown(details(),open:get(),budget())end)
    local function key(r)
        return r.id.."/"..tostring(r.tokens).."/"..r.weight.."/"..r.color.."/"..tostring(r.open).."/"..tostring(r.expandable).."/"..(r.label or "")
    end
    local function entry(r)
        local line = ui.row {id="context-row-"..r.id,w_full=true,h=22,items="center",gap=7,pl=r.depth*14,
            ui.div {id="context-swatch-"..r.id,w=9,h=9,rounded=3,bg=r.color},
            ds.Text {r.label,style="caption",truncate=true,grow=1,min_w=0},
            if r.expandable then ds.Icon {name=if r.open then "alt-arrow-down" else "alt-arrow-right",size=12,color="$text.secondary"} else nil,
            ds.Text {if r.tokens then Usage.grouped(r.tokens) else "—",style="caption",tone="secondary"}}
        if not r.expandable then return line end
        return ui.button {id="context-open-"..r.id,label=r.label,w_full=true,h=22,px=0,py=0,
            bg="#00000000",hover={bg="$hover"},rounded="$radius.sm",cursor="pointer",
            on_click=function()open:set_key({r.id},not r.open)end,line}
    end
    return ui.column {w_full=true,gap="$space.1",
        ui.row {w_full=true,gap=1,ui.each(ui.computed(function()return model:get().segments end),function(r)
            return ui.div {id="context-bar-"..r.id,h=7,basis=0,grow=r.weight,bg=r.color,rounded=2}
        end,{key=key,direction="row",w_full=true,gap=1})},
        ui.each(ui.computed(function()return model:get().legend end),entry,{key=key,w_full=true}),
        -- A measured/estimated discrepancy is not a category or leftover tool.
        ui.show(function()return (details().residual_tokens or 0)~=0 end,function()
            return ds.Text {function()
                local delta=details().residual_tokens or 0
                return "Measured − estimated   "..(if delta<0 then "−" else "+")..Usage.grouped(math.abs(delta))
            end,style="caption",tone="secondary"}
        end)}
end
