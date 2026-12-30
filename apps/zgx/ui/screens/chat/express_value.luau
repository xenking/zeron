-- Mirror Jcode field constraints for immediate feedback. Rust validates every submission.
return function(f, raw)
	local kind = f.kind
	if kind == "input" then
		kind = if f.mode == "number" then "number" elseif f.multiline then "multiline" else "text"
	end
	if kind == "toggle" then return raw end
	if raw == nil or (type(raw) == "string" and not raw:find("%S")) or (type(raw) == "table" and #raw == 0) then
		return nil, if f.required then "Required" else nil
	end
	if kind == "number" then
		local n = tonumber(raw)
		if not n or n ~= n or math.abs(n) == math.huge then return nil, "Enter a number" end
		if f.min and n < f.min then return nil, "Minimum " .. f.min end
		if f.max and n > f.max then return nil, "Maximum " .. f.max end
		return n
	end
	if kind == "text" or kind == "multiline" then
		-- A file reference counts as its submitted label, never as its private ID.
		local length = utf8.len((raw:gsub("%[#draft%-%x+%]", "[#file 1]")))
		if not length then return nil, "Enter valid text" end
		if kind == "text" and raw:find("[\n\r]") then return nil, "Enter one line" end
		if f.min_length and length < f.min_length then return nil, "At least " .. f.min_length .. " characters" end
		local max = f.max_length or 8192
		if length > max then return nil, "Up to " .. max .. " characters" end
	end
	return raw
end
