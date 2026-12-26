class_name CrowdCharacter
extends Node3D
## One of the crowd. It runs in a process group with others, which one of the engine's worker threads takes.

const BLEND := 0.14
const RISE := 7
const NAMES: Array[StringName] = [&"move0", &"move1", &"move2", &"move3", &"move4", &"move5", &"move6", &"move7"]

var player: AnimationPlayer
var body: MeshInstance3D
## Written by the main thread before the groups run.
var clip := 0
var started := -1
## A new pose every so many frames.
var every := 1
var number := 0
var size := 1.0

var _playing := -1
var _owed := 0.0
var _frame := 0


func _process(delta: float) -> void:
	_owed += delta
	_frame += 1
	var changed := _playing != started
	if not changed and (_frame + number) % every != 0:
		return
	if changed:
		player.advance(_owed)
		_playing = started
		player.play(NAMES[clip], 0.0 if clip == RISE else BLEND)
		if player.current_animation_position > 0.0:
			player.seek(0.0)
		_owed = 0.0
	player.advance(_owed)
	_owed = 0.0
