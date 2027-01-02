local ds = require("@ds")
ds.setup()
local rig = require("@app/astra_rig")
local panel = ui.state("panel", "OpenRig")
local section = ui.state("section", "Fleet")
local result = ui.state("result", "Ready")
local prompt = ui.state("prompt", false)
local state = ui.computed(function()
  local r = { section = section:get(), busy=false, notice = "",
    rows = {
      {depth = 0, label = "Test Mac", status="ok", detail = "local", actions = {}},
      {depth = 1, label = "Kernel", status="running", detail = "Operator · Context 42%", actions = {{id="open",label="Open Jcode"}}}
    } }
  if r.section == "Inbox" then
    r.rows = { {depth = 0,label = "Approval",status="pending",detail="Address the next question",actions={{id="offer",label="Smoke test"}}} }
    if prompt:get() then
      r.prompt = {id="confirm",title="Review decision",effect="Record a choice",input="Reason (optional)",required=false}
    end
  end
  return { rig = r }
end)
local function fire(name, item)
  result:set(item.action .. "/" .. (item.id or item.value or ""))
  if item.action == "show" then section:set(item.value) end
  prompt:set(item.action == "click" and item.id == "offer")
end
return ui.column {
  w_full=true,h_full=true,
  ds.Text { function() return if panel:get() == "" then "Closed" else result:get() end },
  ui.show(function() return panel:get() ~= "" end, function() return rig(state,fire,panel) end),
}
