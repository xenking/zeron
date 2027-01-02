local function height(app: any, id: string): number
	local h = app:tree(id):match("^%s*@%d+[^\n]- [%-%d.]+,[%-%d.]+ [%d.]+x([%d.]+)")
	return tonumber(h) :: number
end

test("a run judged away before it hears its own size keeps the height it was laid out at, not a guess", function()
	local app = mount("markdown_window_fixture.luau")
	app:frames(30)
	expect(app:error()).to_be_nil()
	local whole, row = height(app, "#whole"), height(app, "#row")
	expect(row).to_be(whole)
end)

test("scrolling away and back keeps the measured height of all chunks", function()
	local app = mount("markdown_window_fixture.luau")
	app:set_state("markdown_window_count", 10)
	app:set_state("markdown_window_top", 0)
	app:frames(30)
	local measured = height(app, "#whole")
	for _, y in {0, -5000, 0} do
		app:set_state("markdown_window_top", y)
		app:frames(30)
		expect(app:error()).to_be_nil()
		expect(height(app, "#row")).to_be(measured)
	end
end)
