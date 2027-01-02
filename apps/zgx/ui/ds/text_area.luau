local locale = require("@self/locale")
local control = require("@self/control")
local field = require("@self/field")
local Icon = require("@self/icon")
local motion = require("@self/motion")
local Dictation = require("@self/dictation")

export type Submitter = {
	dictating: State<boolean>,
	press: (() -> ())?,
	send: (() -> ())?,
}

export type Props = {
	value: State<string>,
	label: Label?,
	placeholder: (Reactive<string> | Message)?,
	hint: Label?,
	error: Props_error,
	count: field.Count?,
	subject: { soft: number, max: number?, body: number? }?,
	rows: number?,
	max_rows: number?,
	size: control.Size?,
	disabled: boolean?,
	name: (string | Message)?,
	autofocus: boolean?,
	on_submit: ((text: string) -> ())?,
	submitter: Submitter?,
	on_key: ((e: any) -> boolean?)?,
	highlight: any?,
	mono: boolean?,
	dictation: boolean?,
	trailing: Node?,
	media: any?,
	input_id: string?,
	input_ref: Ref?,
	on_focus_change: ((focused: boolean) -> ())?,
	voice_caret: (() -> ())?,
	w: number?,
	w_full: boolean?,
	grow: number?,
}

local PAD_Y = 6
local GAP = 4

local function mic_box(size: control.Size): number
	return if size == "sm" then 20 else 24
end

local function mic_room(size: control.Size): number
	return (control.H[size] - mic_box(size)) / 2
end

local function Mic(spoken: Dictation.Binding, size: control.Size, near: () -> boolean): Node
	local box = mic_box(size)
	local room = mic_room(size)
	local focused = ui.use_state(false)
	local hovered = ui.use_state(false)
	local function shown(): boolean
		return spoken.enabled() and (near() or focused:get() or spoken.dictating:get())
	end
	local p = spoken.press
	return ui.button {
		id = "field-microphone",
		label = function(): string
			return locale.s(if spoken.dictating:get() then "ds.composer.stop_dictating" else "ds.composer.dictate")
		end,
		absolute = true,
		right = ui.raw(room - 1, "even with the field's corner, as TextField's button"),
		bottom = ui.raw(room - 1, "even with the field's corner, as TextField's button"),
		w = box,
		h = box,
		px = 0,
		py = 0,
		justify = "center",
		items = "center",
		rounded = ui.raw(
			control.nest(control.RADIUS[size], room),
			"concentric with the field: its corner less the room round the button"
		),
		bg = function(): string
			if spoken.dictating:get() then
				return "$accent"
			end
			return if hovered:get() then "$hover" else "#00000000"
		end,
		color = function(): string
			if spoken.dictating:get() then
				return "$accent.text"
			end
			return if hovered:get() then "$text.secondary" else "$text.tertiary"
		end,
		cursor = "pointer",
		focus = control.ring,
		dim = false,
		opacity = motion.tween(
			ui.computed(function(): number
				return if shown() then 1 else 0
			end),
			motion.hover()
		),
		pointer_events = function(): string
			return if shown() then "auto" else "none"
		end,
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		on_focus = function()
			focused:set(true)
		end,
		on_blur = function()
			focused:set(false)
		end,
		on_press = p.on_press,
		on_release = p.on_release,
		on_click = p.on_click,
		on_key = p.on_key,
		on_key_up = p.on_key_up,
		ui.show(
			spoken.dictating,
			ui.div {
				w = ui.raw(box / 3, "the stop glyph, a third of its button as in the composer"),
				h = ui.raw(box / 3, "the stop glyph, a third of its button as in the composer"),
				rounded = ui.raw(2, "the stop glyph's corner"),
				bg = "$accent.text",
			},
			Icon { name = "microphone", size = control.ICON[size] - 2 }
		),
	}
end

local function first_line(s: string): string
	return string.match(s, "^[^\n]*") or ""
end

return ui.component(function(props: Props): Node
	local size: control.Size = props.size or "md"
	local value = props.value
	local focused = ui.use_state(false)
	local hovered = ui.use_state(false)
	local measure = ui.ref()
	local spoken: Dictation.Binding? = nil
	local media = props.media
	local trailing = if props.trailing or media then ui.ref() else nil
	if not trailing and props.dictation ~= false and (props.dictation or not props.mono) then
		spoken = Dictation.bind(value, function(): boolean
			return props.disabled == true
		end)
	end
	local function submit()
		if spoken and spoken.before_send() then
			return
		end
		if props.on_submit then
			props.on_submit(value:peek())
		end
	end
	if spoken then
		spoken.send = submit
	end
	local submitter = props.submitter
	if submitter then
		submitter.press = if spoken then spoken.on_send_press else nil
		submitter.send = submit
		ui.effect(function()
			submitter.dictating:set(spoken ~= nil and spoken.dictating:get())
		end)
		ui.on_cleanup(function()
			if submitter.send == submit then
				submitter.press, submitter.send = nil, nil
				submitter.dictating:set(false)
			end
		end)
	end
	local input_ref = if spoken then spoken.editor else props.input_ref or ui.ref()
	local function room(): number
		if trailing then
			local width = trailing.width or 0
			return if width > 0 then math.max(0, width + (if media then PAD_Y else mic_room(size) - 1) + GAP - control.PAD_PT[size]) else 0
		end
		if spoken == nil or not spoken.enabled() then
			return 0
		end
		return mic_box(size) + mic_room(size) - 1 + GAP - control.PAD_PT[size]
	end
	local line = ui.theme.get("zeron.field.line") :: number? or 20
	local rows, max_rows = props.rows or 3, props.max_rows or 10
	local font = if props.mono then "$font.mono" else nil

	-- Measure a single row with both controls beside one another. Using
	-- the current wrap width here would repeatedly stack and unstack the
	-- buttons when the last few letters fit only in the wider layout.
	local function measured(extra: number): number
		value:get()
		if media then media.atoms:get() end
		local el, width = input_ref:peek(), math.max(0, (measure.width or 0) - extra)
		if el and width > 0 then
			local sample = el:text_metrics(width)
			if sample then return sample.wrapped_height end
		end
		return measure.height or line
	end
	local function stacked(): boolean
		if not media then return false end
		if rows > 1 or value:get():find("\n",1,true) or value:get():find("\u{fffc}",1,true) then return true end
		if #media.atoms:get() > 0 and (measure.height or line) > line + 2 then return true end
		local width = if trailing then trailing.width or 0 else 0
		return measured(math.max(0,42-width)) > line + 2
	end
	local height = ui.computed(function(): number
		local h = if media then measured(0) else measure.height or line
		if media then
			-- The natural text metric sees one object character. Account for
			-- the taller image line the rich editor actually paints.
			h = math.max(h, measure.height or 0)
			local _, pictures = value:get():gsub("\u{fffc}", "")
			if pictures > 0 then
				local across = math.max(1, math.floor((measure.width or 0) / 70))
				h = h + math.ceil(pictures / across) * line
			end
			local min = if stacked() then math.max(line * rows, 44) else line
			return math.clamp(h, min, math.max(min,line * max_rows)) + PAD_Y * 2 + 2
		end
		local text = math.clamp(h, line * rows, line * max_rows)
		return (if props.voice_caret then math.max(text, line + 28) else text) + PAD_Y * 2 + 2
	end)

	local count: field.Count? = props.count
	local subject = props.subject
	local body_limit = if subject then subject.body or 72 else 0
	local function long_line(): (number?, number)
		local n = 0
		for line in string.gmatch(value:get() .. "\n", "([^\n]*)\n") do
			n += 1
			local len = utf8.len(line) or #line
			if n > 1 and len > body_limit then
				return n, len
			end
		end
		return nil, 0
	end
	if subject and not count then
		local subject_count: field.Count = {
			of = function()
				return utf8.len(first_line(value:get())) or 0
			end,
			soft = subject.soft,
			max = subject.max,
			say = function(n: number): (string?, boolean?)
				local at, len = long_line()
				if at and n <= subject.soft then
					return locale.s("ds.text_area.line_over", { line = tostring(at), length = tostring(len), limit = tostring(body_limit) }), true
				end
				return nil, nil
			end,
		}
		count = subject_count
	end
	local highlight = props.highlight
	if subject and not highlight then
		highlight = function(text: string, state: number)
			local is_subject = state == 0
			local soft = if is_subject then subject.soft else body_limit
			local spans = {}
			local n = utf8.len(text) or #text
			if n > soft then
				local soft_at = utf8.offset(text, soft + 1) or (#text + 1)
				local hard = if is_subject then subject.max else nil
				local hard_at = if hard and n > hard then utf8.offset(text, hard + 1) else nil
				table.insert(spans, { soft_at, (hard_at or (#text + 1)) - 1, "$palette.amber.500" })
				if hard_at then
					table.insert(spans, { hard_at, #text, "$palette.red.500" })
				end
			end
			return spans, 1
		end
	end

	local input = field.input({
		id = props.input_id,
		atoms = if media then media.atoms else nil,
		atom_style = if media then { bg = "$zeron.chip.bg", color = "$text.primary", padding = { 2, 6, 2 }, radius = 5 } else nil,
		on_atom_press = if media then media.open else nil,
		on_paste = if media then media.paste else nil,
		ref = input_ref,
		value = value,
		label = props.label or props.name or props.placeholder or "",
		placeholder = props.placeholder,
		error = props.error,
		wrap = true,
		highlight = highlight,
		font = font,
		line_height = line,
		on_mount = if props.autofocus
			then function(el)
				el:focus()
			end
			else nil,
		on_focus = if spoken then spoken.on_focus elseif props.on_focus_change then function() props.on_focus_change(true) end else nil,
		on_blur = if spoken then spoken.on_blur elseif props.on_focus_change then function() props.on_focus_change(false) end else nil,
		on_change = if spoken then spoken.on_change else nil,
		on_caret = if spoken
			then function()
				spoken.on_caret()
			end
			else props.voice_caret,
		on_key_up = if spoken then spoken.on_key_up else nil,
		on_key = function(e)
			if spoken then
				if spoken.on_key(e) then
					return true
				end
				if e.key == "Escape" and spoken.dictating:peek() then
					spoken.cancel()
					return true
				end
			end
			if props.on_key and props.on_key(e) then
				return true
			end
			if e.key == "Enter" and e.cmd and props.on_submit then
				submit()
				return true
			end
			return false
		end,
	}, size, focused)
	if spoken or trailing then
		input.pe = function()
			return ui.raw(room(), "clear of the microphone in the corner")
		end
	end
	local area = ui.textarea(input)

	local box = field.frame {
		size = size,
		focused = focused,
		hovered = hovered,
		error = props.error,
		h = ui.tween(height, { duration = 160, ease = "out(3)" }),
		py = "$zeron.space.tight",
		items = "stretch",
		relative = true,
		overflow = "hidden",
		w_full = true,
		on_file_drop = if media then media.drop else nil,
		on_click = function()
			local el = input_ref:peek()
			if el then
				el:focus()
			end
		end,
		area,
		ui.text {
			ref = measure,
			absolute = true,
			left = control.PAD_PT[size],
			right = function(): number
				return control.PAD_PT[size] + room()
			end,
			top = 0,
			opacity = 0,
			pointer_events = "none",
			aria_hidden = true,
			wrap = true,
			font = font,
			text_size = control.TEXT[size],
			line_height = line,
			function()
				local text = value:get()
				if media then text = media.measure(text) end
				return text .. "\u{200B}"
			end,
		},
		if trailing then ui.div {
			ref = trailing, absolute = true, items = "end", gap = if media then 2 else 0,
			direction = function() return if stacked() then "column" else "row" end,
			right = ui.raw(if media then PAD_Y else mic_room(size) - 1, "align with the field's right corner"),
			bottom = ui.raw(if media then PAD_Y else mic_room(size) - 1, "align with the field's bottom corner"),
			if media then media.button else nil,
			props.trailing,
		} elseif spoken then ui.show(
				spoken.enabled,
				Mic(spoken, size, function(): boolean
					return focused:get() or hovered:get()
				end)
			)
			else nil,
	}
	return field.wrap {
		label = props.label,
		hint = props.hint,
		error = props.error,
		count = count,
		size = size,
		box = box,
		disabled = props.disabled,
		w = if props.w_full then nil else (props.w or 320),
		w_full = props.w_full,
		grow = props.grow,
	}
end)
