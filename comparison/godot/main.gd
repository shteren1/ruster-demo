extends Node3D
## Plays the recording of the battle with the engine's own skeletons, AnimationPlayers, shadows and levels of detail.
##
## After "--": count=100 seconds=20 out=FILE threads=8 lod=1 lod_pixels=12.0 picture=FILE at=SECONDS timing=1 present=1

const WARM_UP := 3.0
const LAMPS := 8
const UNIT := 7
const LOD_PIXELS: Array[float] = [110.0, 50.0]
const SUN := Vector3(-0.45, 0.8, 0.4)
const FOG := Color(0.035, 0.045, 0.085)

var options := {
	"count": "100", "seconds": "60", "out": "", "threads": "8", "lod": "1", "lod_pixels": "12.0", "picture": "", "at": "0",
	"timing": "1", "present": "1", "vsync": "0", "renderer": "", "render_thread": "", "quit": "0", "shadows": "1",
}

# The recording.
var data: PackedFloat32Array
var starts: PackedInt64Array
var steps := 0
var count := 0
var most := 0
var step_time := 0.0
var reach := 0.0

var characters: Array[CrowdCharacter] = []
var flashes: PackedFloat32Array
var heights: PackedFloat32Array
var materials: Array[ShaderMaterial] = []
var camera := Camera3D.new()
var glows := MultiMesh.new()
var label := Label.new()
var lod := true
var time := 0.0
var shown_step := -1

# The benchmark.
var last_ticks := 0
var bench_time := 0.0
var frames: PackedFloat32Array
## Frames of more than a fifth of a second: the window system holds the program up, for example with the screen off.
var stalls := 0
var sums := {"gpu": 0.0, "cpu": 0.0, "draws": 0.0, "triangles": 0.0, "script": 0.0}
var done := false
## What this script takes to move everybody, in milliseconds.
var script_time := 0.0
var recent := 0
var recent_time := 0.0


func _ready() -> void:
	var arguments := OS.get_cmdline_user_args()
	var asked := phone_arguments() if arguments.is_empty() else PackedStringArray()
	for argument in arguments + asked:
		var parts := argument.split("=", true, 1)
		if parts.size() == 2:
			options[parts[0]] = parts[1]
	if not asked.is_empty() and (options.renderer != "" or options.render_thread != ""):
		# The engine takes these two at its start only.
		var again := PackedStringArray()
		if options.renderer != "":
			again.append_array(["--rendering-method", options.renderer])
		if options.render_thread != "":
			again.append_array(["--render-thread", options.render_thread])
		again.append("--")
		again.append_array(asked)
		OS.set_restart_on_exit(true, again)
		get_tree().quit()
		return
	lod = options.lod == "1"
	read_battle("res://data/battle%s.bin" % options.count)
	build_light()
	build_arena()
	build_crowd()
	build_glows()
	add_child(camera)
	camera.fov = rad_to_deg(0.80)
	camera.near = 0.2
	camera.far = 200.0
	label.position = Vector2(24, 20)
	label.add_theme_font_size_override("font_size", 28)
	add_child(label)
	get_viewport().mesh_lod_threshold = float(options.lod_pixels) if lod else 0.0
	RenderingServer.viewport_set_measure_render_time(get_viewport().get_viewport_rid(), options.timing == "1")
	Engine.max_fps = 0
	# "Disabled" is not to be had on many phones, and then Godot waits for the display. "Mailbox" does not wait there.
	if options.vsync == "1":
		DisplayServer.window_set_vsync_mode(DisplayServer.VSYNC_ENABLED)
	elif options.vsync == "mailbox":
		DisplayServer.window_set_vsync_mode(DisplayServer.VSYNC_MAILBOX)
	if options.present == "0":
		# Whole frames, but none is given to the window system. The signal comes when all of the last frame is done.
		RenderingServer.render_loop_enabled = false
		get_tree().process_frame.connect(func() -> void: RenderingServer.force_draw(false, get_process_delta_time()))
	if options.picture != "":
		take_picture.call_deferred()


## On Android: what `adb shell setprop debug.crowd "count=200 seconds=20"` asks for.
func phone_arguments() -> PackedStringArray:
	var output: Array = []
	if OS.get_name() == "Android" and OS.execute("/system/bin/getprop", ["debug.crowd"], output) == 0 and not output.is_empty():
		return String(output[0]).strip_edges().split(" ", false)
	return PackedStringArray()


func read_battle(path: String) -> void:
	data = FileAccess.get_file_as_bytes(path).to_float32_array()
	steps = int(data[0])
	count = int(data[1])
	most = int(data[2])
	step_time = data[3]
	reach = data[4]
	var at := 5 + count * 2 + steps
	starts.resize(steps)
	for step in steps:
		starts[step] = at
		at += int(data[5 + count * 2 + step])


func build_light() -> void:
	var environment := Environment.new()
	environment.background_mode = Environment.BG_COLOR
	environment.background_color = FOG.linear_to_srgb()
	environment.ambient_light_source = Environment.AMBIENT_SOURCE_DISABLED
	environment.reflected_light_source = Environment.REFLECTION_SOURCE_DISABLED
	var world := WorldEnvironment.new()
	world.environment = environment
	add_child(world)
	var sun := DirectionalLight3D.new()
	sun.light_color = Color(1.0, 0.896, 0.736).linear_to_srgb()
	sun.light_energy = 1.25
	sun.shadow_enabled = options.shadows == "1"
	sun.directional_shadow_mode = DirectionalLight3D.SHADOW_ORTHOGONAL
	sun.directional_shadow_max_distance = (reach * 1.2 + 3.0) * 1.16 + reach + 3.0
	sun.directional_shadow_fade_start = 1.0
	add_child(sun)
	sun.look_at_from_position(SUN, Vector3.ZERO)


func new_material(from: MeshInstance3D) -> ShaderMaterial:
	var old := from.mesh.surface_get_material(0) as BaseMaterial3D
	var material := ShaderMaterial.new()
	material.shader = preload("res://lit.gdshader")
	material.set_shader_parameter("picture", old.albedo_texture)
	materials.append(material)
	return material


func build_arena() -> void:
	var arena: Node = preload("res://data/arena.glb").instantiate()
	add_child(arena)
	var material: ShaderMaterial = null
	for piece: MeshInstance3D in arena.find_children("*", "MeshInstance3D", true, false):
		if material == null:
			material = new_material(piece)
		piece.material_override = material
		piece.cast_shadow = (
			GeometryInstance3D.SHADOW_CASTING_SETTING_ON if piece.name.begins_with("casts")
			else GeometryInstance3D.SHADOW_CASTING_SETTING_OFF
		)


func build_crowd() -> void:
	var scenes: Array[PackedScene] = []
	var looks: Array[ShaderMaterial] = []
	for model in 8:
		scenes.append(load("res://data/character%d.glb" % model))
		looks.append(null)
	# The worker threads take whole groups. With one for every character they spend more time on fetching than on working.
	var groups: Array[Node] = []
	for i in mini(int(options.threads), count):
		var group := Node3D.new()
		group.process_thread_group = Node.PROCESS_THREAD_GROUP_SUB_THREAD
		group.process_thread_group_order = 1
		add_child(group)
		groups.append(group)
	flashes.resize(count)
	heights.resize(count)
	for i in count:
		var model := int(data[5 + i * 2])
		var root := scenes[model].instantiate()
		root.set_script(preload("res://character.gd"))
		var character := root as CrowdCharacter
		character.player = root.find_children("*", "AnimationPlayer", true, false)[0]
		character.body = root.find_children("*", "MeshInstance3D", true, false)[0]
		character.number = i
		if looks[model] == null:
			looks[model] = new_material(character.body)
			for move in 2:
				character.player.get_animation("move%d" % move).loop_mode = Animation.LOOP_LINEAR
		character.body.material_override = looks[model]
		character.player.callback_mode_process = AnimationMixer.ANIMATION_CALLBACK_MODE_PROCESS_MANUAL
		character.size = data[6 + i * 2]
		heights[i] = character.body.mesh.get_aabb().size.y * data[6 + i * 2]
		if groups.is_empty():
			character.process_priority = 1
			add_child(character)
		else:
			groups[i % groups.size()].add_child(character)
		characters.append(character)


func build_glows() -> void:
	var quad := QuadMesh.new()
	quad.size = Vector2(2, 2)
	glows.transform_format = MultiMesh.TRANSFORM_3D
	glows.mesh = quad
	glows.instance_count = most
	glows.custom_aabb = AABB(Vector3(-40, -5, -40), Vector3(80, 30, 80))
	var show_glows := MultiMeshInstance3D.new()
	show_glows.multimesh = glows
	var material := ShaderMaterial.new()
	material.shader = preload("res://glow.gdshader")
	show_glows.material_override = material
	show_glows.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF
	add_child(show_glows)


func _process(delta: float) -> void:
	time += minf(delta, 0.1)
	var before := Time.get_ticks_usec()
	show_moment()
	script_time = (Time.get_ticks_usec() - before) / 1000.0
	if options.picture == "":
		measure()


func show_moment() -> void:
	var moment := time / step_time
	var step := int(moment) % (steps - 1)
	var part := moment - floorf(moment)
	var a := starts[step]
	var b := starts[step + 1]
	var eye := Vector3(data[a], data[a + 1], data[a + 2]).lerp(Vector3(data[b], data[b + 1], data[b + 2]), part)
	camera.look_at_from_position(eye, Vector3(0.0, 0.8, 0.0))

	if step != shown_step:
		shown_step = step
		var places := PackedVector4Array()
		var colours := PackedVector4Array()
		for lamp in LAMPS:
			var l := a + 3 + lamp * 8
			places.append(Vector4(data[l], data[l + 1], data[l + 2], data[l + 3]))
			colours.append(Vector4(data[l + 4], data[l + 5], data[l + 6], 0.0))
		for material in materials:
			material.set_shader_parameter("lamp_places", places)
			material.set_shader_parameter("lamp_colours", colours)
		var glow := a + 3 + LAMPS * 8 + count * UNIT
		var many := int(data[glow])
		var buffer := data.slice(glow + 1, glow + 1 + many * 12)
		buffer.resize(most * 12)
		glows.buffer = buffer
		glows.visible_instance_count = many
		for i in count:
			var u := b + 3 + LAMPS * 8 + i * UNIT
			var character := characters[i]
			character.clip = int(data[u + 5])
			character.started = int(data[u + 6])
			var flash := data[u + 4]
			if flash != flashes[i]:
				flashes[i] = flash
				character.body.set_instance_shader_parameter("flash", flash)

	var pixels_per := get_viewport().get_visible_rect().size.y / (2.0 * tan(0.40))
	var first := a + 3 + LAMPS * 8
	var second := b + 3 + LAMPS * 8
	for i in count:
		var character := characters[i]
		var to := Vector3(data[second], data[second + 1], data[second + 2])
		var from := Vector3(data[first], data[first + 1], data[first + 2])
		# One that comes back appears in its new place.
		var place := from.lerp(to, part) if from.distance_squared_to(to) < 1.0 else to
		var yaw := lerpf(data[first + 3], data[second + 3], part)
		character.transform = Transform3D(Basis(Vector3.UP, yaw) * character.size, place)
		if lod:
			var pixels := heights[i] * pixels_per / maxf(eye.distance_to(place), 0.1)
			character.every = 1 if pixels > LOD_PIXELS[0] else (2 if pixels > LOD_PIXELS[1] else 3)
		first += UNIT
		second += UNIT


func measure() -> void:
	var ticks := Time.get_ticks_usec()
	var took := (ticks - last_ticks) / 1e6
	last_ticks = ticks
	if took > 1.0 or done:
		return
	recent += 1
	recent_time += took
	if recent_time > 0.5:
		label.text = "Godot %s, %s\n%d fps, %d characters" % [
			Engine.get_version_info().string, RenderingServer.get_current_rendering_method(), roundi(recent / recent_time), count
		]
		recent = 0
		recent_time = 0.0
	bench_time += took
	if bench_time < WARM_UP:
		return
	frames.append(took)
	if took > 0.2:
		stalls += 1
	var viewport := get_viewport().get_viewport_rid()
	sums.gpu += RenderingServer.viewport_get_measured_render_time_gpu(viewport)
	sums.cpu += RenderingServer.viewport_get_measured_render_time_cpu(viewport) + RenderingServer.get_frame_setup_time_cpu()
	sums.script += script_time
	sums.draws += RenderingServer.get_rendering_info(RenderingServer.RENDERING_INFO_TOTAL_DRAW_CALLS_IN_FRAME)
	sums.triangles += RenderingServer.get_rendering_info(RenderingServer.RENDERING_INFO_TOTAL_PRIMITIVES_IN_FRAME)
	if bench_time >= WARM_UP + float(options.seconds):
		done = true
		report()


func fps(times: PackedFloat32Array) -> float:
	var sum := 0.0
	for t in times:
		sum += t
	return times.size() / maxf(sum, 1e-6)


func report() -> void:
	var sorted := frames.duplicate()
	sorted.sort()
	var n := sorted.size()
	var quarter := maxi(n / 4, 1)
	var size := get_window().size
	var result := {
		"version": Engine.get_version_info().string,
		"system": "%s %s" % [OS.get_name(), Engine.get_architecture_name()],
		"gpu": RenderingServer.get_video_adapter_name(),
		"backend": "%s (%s)" % [RenderingServer.get_current_rendering_method(), RenderingServer.get_current_rendering_driver_name()],
		"width": size.x, "height": size.y,
		"characters": count,
		"threads": int(options.threads),
		"lod": lod,
		"msaa": get_viewport().msaa_3d == Viewport.MSAA_4X,
		"shadows": options.shadows == "1",
		"frames": n,
		"presented": options.present == "1",
		"vsync": DisplayServer.window_get_vsync_mode(),
		"stalls": stalls,
		"fps": fps(frames),
		"fps_slowest_hundredth": fps(sorted.slice(n - maxi(n / 100, 1))),
		"ms_p50": sorted[(n - 1) / 2] * 1000.0,
		"ms_p99": sorted[roundi((n - 1) * 0.99)] * 1000.0,
		"gpu_ms": sums.gpu / n,
		"render_cpu_ms": sums.cpu / n,
		"script_ms": sums.script / n,
		"draws": sums.draws / n,
		"triangles": sums.triangles / n,
		"fps_first_quarter": fps(frames.slice(0, quarter)),
		"fps_last_quarter": fps(frames.slice(n - quarter)),
	}
	var text := JSON.stringify(result, "  ", false)
	print(text)
	var path: String = options.out if options.out != "" else "user://benchmark.json"
	var file := FileAccess.open(path, FileAccess.WRITE)
	if file:
		file.store_string(text + "\n")
	label.text = "Godot %s, %s\n%.1f fps with %d characters\nslowest 1 %%: %.1f fps" % [
		result.version, result.backend, result.fps, count, result.fps_slowest_hundredth
	]
	if options.quit == "1":
		get_tree().quit()


## Runs the battle to a moment in equal steps and saves what it looks like.
func take_picture() -> void:
	label.hide()
	await get_tree().process_frame
	while time < float(options.at):
		await get_tree().process_frame
	set_process(false)
	for i in 3:
		await RenderingServer.frame_post_draw
	get_viewport().get_texture().get_image().save_png(options.picture)
	get_tree().quit()
