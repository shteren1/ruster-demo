shader_type spatial;
// Discs, streaks and rings of light, all in one draw. The twelve numbers of an instance are not a transform:
// place and radius, colour and kind, direction of a streak.
render_mode unshaded, blend_add, depth_draw_never, cull_disabled, shadows_disabled, fog_disabled, skip_vertex_transform;

varying vec2 at;
varying flat vec4 colour;

void vertex() {
	mat4 rows = transpose(MODEL_MATRIX);
	vec4 place = rows[0];
	colour = rows[1];
	at = UV * 2.0 - 1.0;
	vec3 right = INV_VIEW_MATRIX[0].xyz * place.w;
	vec3 up = INV_VIEW_MATRIX[1].xyz * place.w;
	if (colour.a > 1.5) {
		right = vec3(place.w, 0.0, 0.0);
		up = vec3(0.0, 0.0, place.w);
	} else if (colour.a > 0.5) {
		up = rows[2].xyz;
		right = normalize(cross(up, INV_VIEW_MATRIX[3].xyz - place.xyz) + vec3(0.0, 0.00001, 0.0)) * place.w;
	}
	VERTEX = (VIEW_MATRIX * vec4(place.xyz + right * at.x + up * at.y, 1.0)).xyz;
}

void fragment() {
	float r = length(at);
	float light = max(1.0 - r, 0.0);
	light = light * light + pow(light, 6.0) * 1.5;
	if (colour.a > 1.5) {
		light = pow(max(1.0 - abs(r - 0.8) * 5.0, 0.0), 2.0);
	}
	ALBEDO = colour.rgb * light;
}
