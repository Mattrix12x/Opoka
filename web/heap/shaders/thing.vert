layout(location = 0) in vec3 corner;
layout(location = 1) in vec3 normal;
layout(location = 2) in vec4 across;    // the four columns of a matrix, and a colour in what is left
layout(location = 3) in vec4 up;
layout(location = 4) in vec4 along;
layout(location = 5) in vec3 place;
uniform mat4 view;
uniform mat4 sun;
out vec3 colour;
out vec3 facing;
out vec3 where;
out vec4 lit;
void main() {
    mat3 turn = mat3(across.xyz, up.xyz, along.xyz);
    where = turn * corner + place;
    facing = normalize(turn * (normal / vec3(dot(turn[0], turn[0]), dot(turn[1], turn[1]), dot(turn[2], turn[2]))));
    colour = vec3(across.w, up.w, along.w);
    lit = sun * vec4(where + facing * 0.03, 1.0);
    gl_Position = view * vec4(where, 1.0);
}
