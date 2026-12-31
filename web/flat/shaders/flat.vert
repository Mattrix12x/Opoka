layout(location = 0) in vec2 place;
layout(location = 1) in vec2 at;      // where in the texture, or how far from the middle of the box
layout(location = 2) in vec4 colour;
layout(location = 3) in vec4 shape;   // half the width and the height, the radius, and how thick; what thick is less than 0 is a picture
uniform vec2 size;
out vec2 where;
out vec2 on;
flat out vec4 form;
out vec4 tint;
void main() {
    where = place;
    on = at;
    form = shape;
    tint = colour;
    gl_Position = vec4(place.x / size.x * 2.0 - 1.0, 1.0 - place.y / size.y * 2.0, 0.0, 1.0);
}
