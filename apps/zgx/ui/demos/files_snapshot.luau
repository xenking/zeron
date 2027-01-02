-- Small, stable gallery project. Keep examples independent of the developer's checkout.
local texts = {
	["README.md"] = "# Comet\n\nA tiny theme preview.\n\nOpen index.html in a browser.\n",
	["index.html"] = '<!doctype html>\n<link rel="stylesheet" href="src/theme.css">\n<h1>Comet</h1>\n',
	["src/theme.css"] = "body {\n  color: #e5e7ff;\n  background: #181720;\n}\n",
	["notes/palette.md"] = "# Palette\n\n- Midnight\n- Periwinkle\n",
}
local files = {
	"apps/zgx/ui/assets/pictures/circles.png\t9589",
	"build/\t0\tignored",
	"build/preview.bin\t2048\tignored",
}
local changes = { ["src/theme.css"] = "modified", ["notes/palette.md"] = "added" }
for path, text in texts do
	table.insert(files, path .. "\t" .. tostring(#text) .. "\t" .. (changes[path] or ""))
end
table.sort(files)

return {
	root = "~/code/comet",
	name = "comet",
	files = table.concat(files, "\n"),
	texts = texts,
	images = { ["apps/zgx/ui/assets/pictures/circles.png"] = { 2400, 600 } },
}
