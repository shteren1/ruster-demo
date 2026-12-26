shader_type spatial;
// The same light as the other engine: one sun with a shadow, sky and ground, eight lamps per vertex.
render_mode diffuse_lambert, specular_disabled, ambient_light_disabled;

uniform sampler2D picture : source_color, filter_linear_mipmap, repeat_enable;
uniform vec4 lamp_places[8];
uniform vec4 lamp_colours[8];
instance uniform float flash = 0.0;

const vec3 SKY = vec3(0.34, 0.42, 0.62);
const vec3 GROUND = vec3(0.20, 0.16, 0.17);
const vec3 HAZE = vec3(0.035, 0.045, 0.085);

varying vec3 lamps;
// How far the surface faces up, 0 to 1, or below 0 where it glows by itself.
varying float up;

void vertex() {
	vec3 world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
	vec3 normal = normalize(mat3(MODEL_MATRIX) * NORMAL);
	lamps = vec3(0.0);
	for (int i = 0; i < 8; i++) {
		vec3 to = lamp_places[i].xyz - world;
		float d2 = dot(to, to);
		float reach = lamp_places[i].w;
		if (d2 >= reach * reach) {
			continue;
		}
		float fade = max(1.0 - d2 / (reach * reach), 0.0);
		lamps += lamp_colours[i].rgb * (fade * fade * (max(dot(normal, to) * inversesqrt(d2 + 0.01), 0.0) * 0.75 + 0.25));
	}
	up = UV2.x > 0.5 ? -1.0 : normal.y * 0.5 + 0.5;
}

void fragment() {
	vec3 albedo = texture(picture, UV).rgb;
	float glows = up < 0.0 ? 1.0 : 0.0;
	float edge = 1.0 - max(dot(NORMAL, VIEW), 0.0);
	vec3 light = albedo * (mix(GROUND, SKY, up) + lamps) + SKY * (edge * edge * edge * 0.18);
	float brighter = 1.0 + 1.2 * flash;
	ALBEDO = albedo * ((1.0 - glows) * brighter);
	EMISSION = mix(light, albedo * 1.6, glows) * brighter + vec3(0.10, 0.06, 0.03) * flash;
	FOG = vec4(HAZE, 1.0 - exp(-length(VERTEX) * 0.006));
}
