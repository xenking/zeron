-- A detail belongs to one visible row and reads only the current replay cut.
local S = require("@app/screens/chat/trace/style")
local Code = require("@app/screens/chat/tool_code")

return function(c,id)
	local function d()
		local record=c.data().detail
		return if record and record.id==id then record else {}
	end
	local function links() return c.page().links or {} end
	local function workflow() return c.page().mode=="workflow" end
	local function allowed(name)
		return not workflow() and table.find(d().jumps or {},name)~=nil
	end
	local function jump(action,icon,title,can)
		return ui.show(can,function()
			return S.action(action.."-jump",icon,title,function() c.send(action,id) end)
		end)
	end
	local raw,full=ui.use_state(false),ui.use_state(false)
	local function source() return if raw:get() then d().input or "" else d().command or d().input or "" end
	local function output()
		local t=d()
		if t.error and t.output and t.error~=t.output then return t.error.."\n"..t.output end
		return t.error or t.output or ""
	end
	local function language()
		if raw:get() or not d().command then return nil end
		return if d().title=="codemode" then "javascript" else "shell"
	end
	local function cell(value,key,wide)
		local input=key=="input"
		return ui.show(function() return value()~="" end,function()
			return ui.row {id="trace-cell-"..key,grow=if wide then 1 else 0,basis=if wide then 0 else nil,w_full=not wide,min_w=0,items="start",gap="$space.1",
				rounded="$radius.sm",bg="$zeron.secondary.bg",px="$space.1",py="$space.1",
				ui.scroll {w_full=true,grow=1,min_w=0,basis=0,max_h=function() return if full:get() then 312 else 145 end,
					Code.block(value,"trace-text-"..key,if input then language else nil)},
				ui.row {items="center",shrink=0,
					if input then ui.show(function() return d().input~=nil and d().command~=nil end,function()
						return S.action("input","document","Raw arguments",function()raw:toggle()end,function()return raw:get()end)
					end) else S.action("output","expand-arrows","Expand output",function()full:toggle()end,function()return full:get()end),
					S.action("copy-"..key,"copy","Copy "..key,function() ui.clipboard.write(value()) end),
				},
			}
		end)
	end
	local function scope(field,kind)
		local function value() return d()[field] end
		return ui.show(function()return value()~=nil and value()~="" end,function()
			local function lit()return c.data()[field]==value()end
			return S.chip("scope-"..field,value,function() c.send(field,nil,if lit() then "" else value()) end,lit,"$text.primary",
				function()return (if lit() then "Clear " else "Filter by ")..kind.."  ·  "..(value() or "")end)
		end)
	end
	local function owner()
		local t,l=d(),links()
		local parts={}
		if l.sender then table.insert(parts,"From "..l.sender) end
		if l.owner and l.owner~=t.actor then table.insert(parts,"Owner "..l.owner) end
		if l.recipient and l.recipient~=l.owner and l.recipient~=t.actor then table.insert(parts,"To "..l.recipient) end
		if l.actor and l.actor~=t.actor then table.insert(parts,"By "..l.actor) end
		if l.role and l.role~=t.title then table.insert(parts,l.role) end
		if t.start_ms or t.end_ms then table.insert(parts,S.timing(t)) end
		if t.exec_ms and t.exec_ms~=t.start_ms then table.insert(parts,"Executing at "..S.time(t.exec_ms,true)) end
		return table.concat(parts,"  ·  ")
	end
	local edges=ui.computed(function()
		local items={}
		for _,edge in ipairs(d().edges or {}) do
			if edge.id~=d().retry then table.insert(items,edge) end
		end
		return items
	end)
	local function io()
		return ui.presence(function()
			return if c.width()>=570 and not full:get() then "row" else "column"
		end,function(layout)
			return (if layout=="row" then ui.row else ui.column) {w_full=true,min_w=0,items="stretch",gap="$space.1",
				cell(source,"input",layout=="row"),cell(output,"output",layout=="row")}
		end,{w_full=true,min_w=0})
	end
	local function payload()
		return source()~="" or output()~=""
	end
	return ui.row {id="trace-detail",w_full=true, min_w=0,shrink=0,bg="$zeron.tone.neutral.wash",
		items="start",gap="$space.2",pr="$space.2",py="$space.1",
		pl=function() return if c.width()>=580 then "$space.6" else "$space.2" end,
		ui.column {grow=1,min_w=0,basis=0,shrink=0,gap="$space.1",
			ui.show(function()return workflow() or (d().actor~=nil and not payload()) end,function()
				return ui.row {w_full=true,items="center",gap="$space.1",flex_wrap=true,
					scope("actor","participant"),
					if workflow() then scope("host","host") else nil,
					if workflow() then S.text(owner,"$text.secondary") else nil}
			end),
			ui.show(function() return c.width()<530 end,function()
				return S.caption(function() return S.status(d()) end,function() return S.color(d()) end)
			end),
			require("@app/screens/chat/trace/usage").detail(d),
			ui.show(function()return d().description~=nil and (not payload() or d().description~=d().label) and d().description~=d().title end,
				function()return S.text(function()return d().description or "" end)end),
			ui.show(payload,io),
			ui.show(function()
				local t=d()
				return not payload() and not t.description and not t.usage and not workflow() and not t.actor
			end,function()
				return S.caption(function()
					local t=d()
					if t.kind=="turn" then return S.count(t.children or 0,"step") end
					if t.status=="running" or t.status=="queued" then return "No output yet" end
					if t.kind=="gap" then return "No activity recorded in this interval." end
					return if t.start_ms or t.end_ms then S.timing(t) else "The source did not include a result."
				end)
			end),
			ui.show(function() return d().truncated or (d().omitted or 0)>0 end,function()
				return S.caption("Partial output · only the recorded excerpt is shown")
			end),
			ui.show(function()return #(d().files or {})>0 and source()=="" end,function()
				return S.text(function()return table.concat(d().files or {},"\n")end)
			end),
			ui.show(function() return #edges:get()>0 end,function()
				return ui.each(edges,function(link)
					local title=(if link.incoming then "← " else "→ ")..link.relation.."  ·  "..link.title
					return S.chip("link-"..link.id,title,function() c.send("reveal",link.id) end,nil,"$text.primary",title)
				end,{key=function(t)return t.id.."/"..t.relation..tostring(t.incoming)end,w_full=true,direction="row",flex_wrap=true})
			end),
			ui.show(function() return (d().edges_omitted or 0)>0 end,function()
				return S.caption(function()return tostring(d().edges_omitted).." more connections" end)
			end),
		},
		ui.row {id="trace-actions",w=50,shrink=0,flex_wrap=true,items="center",justify="start",
			ui.show(function()return d().retry~=nil end,function()
				return S.action("retry","restart","View recorded retry",function() if d().retry then c.send("reveal",d().retry) end end)
			end),
			jump("message","chat-round-line","Jump to message",function()return allowed("message")end),
			jump("result","eye","View result",function()return allowed("result")end),
			jump("turn_diff","document","Turn diff",function()return allowed("turn_diff")end),
			ui.show(function()
				return c.page().mode=="session" and (d().kind=="turn" or d().turn~=nil) and not (c.data().replay or {}).active
			end,function()
				return S.action("turn-jump","arrow-right","Open turn",function() c.send("turn",d().turn or id) end)
			end),
			jump("open_session","chat-round-line",function() return if workflow() then links().session_label or "Open executing session" else "Open agent chat" end,function()return links().session==true or allowed("session")end),
			jump("fleet","user-rounded","Locate in Fleet",function()return links().fleet==true end),
		},
	}
end
