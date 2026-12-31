--!strict
-- The local profile supplies the same palette library as the standard
-- appearance picker. Zeron's built-in dark and light bases stay untouched.
local palettes = require("@ds/palettes")

local dark = ui.persist("theme_dark", "zeron-dark")

-- An original warm palette. Semantic roles feed the existing Zeron token
-- generator for controls, chat, code, diffs, charts and the terminal.
local ristretto: palettes.Palette = {
	id = "ristretto",
	name = "Ristretto",
	kind = "dark",
	background = "#211c1a",
	shell = "#1d1918",
	card = "#27211f",
	raised = "#38302d",
	text = "#f4e9d9",
	muted = "#cbbcaf",
	faint = "#ab9c91",
	accent = "#efb37b",
	danger = "#ff9992",
	warning = "#ebcc78",
	success = "#accf99",
	syntax = {
		"#b5a497", "#ffa391", "#bed791", "#dfb3ea", "#e7cb89", "#9ed4dc",
		"#efbd92", "#f4e9d9", "#cbbcaf", "#ff9992", "#e5b8c5", "#f4e9d9",
	},
	ansi = {
		"#a0968b", "#f8958c", "#accf99", "#ebcc78", "#94bfdf", "#d7acd6", "#91ccc2", "#ddd1c0",
		"#ab9c91", "#ffaba1", "#c4e3a9", "#ffda8f", "#b8d7f8", "#e9bde6", "#a8e4de", "#fff6e7",
	},
}

if dark:peek() ~= ristretto.id and dark:peek() ~= "zeron-dark" then
	dark:set("zeron-dark")
end
ui.effect(function()
	palettes.library():set({
		state = "ready",
		list = { ristretto },
		entries = { { id = ristretto.id, name = ristretto.name, source = "builtin", variants = { ristretto.id } } },
		chosen = { dark = dark:get() },
	})
end)

return { dark = dark }
