in vec2 where;
in vec2 on;
flat in vec4 form;
in vec4 tint;
uniform sampler2D letters;
uniform sampler2D image;
uniform vec4 inside;                  // the part that can be seen: left, top, right, bottom
out vec4 point;
void main() {
    vec4 letter = texture(letters, on);
    vec4 seen = texture(image, on);
    if (where.x < inside.x || where.y < inside.y || where.x >= inside.z || where.y >= inside.w) discard;
    if (form.w == -1.0) { point = vec4(tint.rgb, tint.a * letter.r); return; }
    if (form.w == -2.0) { point = seen * tint; return; }
    // How far outside of the box with round corners this point is.
    vec2 q = abs(on) - form.xy + form.z;
    float far = min(max(q.x, q.y), 0.0) + length(max(q, vec2(0.0))) - form.z;
    float cover = clamp(0.5 - far, 0.0, 1.0);
    if (form.w > 0.0) cover *= clamp(0.5 + far + form.w, 0.0, 1.0);
    point = vec4(tint.rgb, tint.a * cover);
}
