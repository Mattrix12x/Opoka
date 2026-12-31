in vec3 colour;
in vec3 facing;
in vec3 where;
in vec4 lit;
uniform sampler2D shadow;
uniform vec3 to_sun;
uniform vec3 eye;
uniform vec3 sky;
out vec4 point;
void main() {
    vec3 n = normalize(facing), v = normalize(eye - where), h = normalize(v + to_sun);
    vec3 s = lit.xyz * 0.5 + 0.5;
    float seen = 0.0;
    for (int x = -1; x <= 1; x++) for (int y = -1; y <= 1; y++)
        seen += texture(shadow, s.xy + vec2(x, y) / 4096.0).r > s.z - 0.0006 ? 1.0 / 9.0 : 0.0;
    // The texture ends somewhere, and what lies behind its edge is in the sun.
    vec2 edge = min(s.xy, 1.0 - s.xy);
    seen = mix(1.0, seen, smoothstep(0.0, 0.03, min(edge.x, edge.y)));
    float sun = max(dot(n, to_sun), 0.0) * seen;
    vec3 light = vec3(1.0, 0.88, 0.70) * 1.05 * sun + mix(vec3(0.07, 0.05, 0.04), sky * 0.26, n.y * 0.5 + 0.5);
    vec3 c = colour * colour * light + vec3(1.0, 0.9, 0.7) * pow(max(dot(n, h), 0.0), 60.0) * 0.25 * seen;
    c = mix(c, sky, 1.0 - exp(-length(eye - where) * 0.012));
    c = c * (2.51 * c + 0.03) / (c * (2.43 * c + 0.59) + 0.14);
    point = vec4(pow(c, vec3(1.0 / 2.2)), 1.0);
}
