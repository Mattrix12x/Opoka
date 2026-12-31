layout(location = 0) in vec3 corner;
layout(location = 1) in vec3 normal;
layout(location = 2) in vec3 place;
uniform vec4 view;   // how far it is turned around, how far down, and the shape of the picture
out vec3 colour;
void main() {
    vec3 p = corner * vec3(0.42, 0.5 + place.y, 0.42) + vec3(place.x, place.y * 0.5, place.z);
    float s = sin(view.x), c = cos(view.x);
    p = vec3(c * p.x - s * p.z, p.y, s * p.x + c * p.z);
    vec3 n = vec3(c * normal.x - s * normal.z, normal.y, s * normal.x + c * normal.z);
    s = sin(view.y); c = cos(view.y);
    p = vec3(p.x, c * p.y - s * p.z, s * p.y + c * p.z);
    p.z -= 46.0;
    float light = 0.35 + 0.65 * max(0.0, dot(n, normalize(vec3(0.4, 0.8, 0.45))));
    vec3 low = vec3(0.05, 0.12, 0.30), high = vec3(1.0, 0.55, 0.25);
    colour = mix(low, high, smoothstep(0.0, 4.5, place.y)) * light * smoothstep(75.0, 35.0, -p.z);
    gl_Position = vec4(p.x * 1.9 / view.z, p.y * 1.9, -1.002 * p.z - 0.2, -p.z);
}
