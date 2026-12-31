in vec3 colour;
out vec4 point;
void main() {
    point = vec4(pow(colour, vec3(1.0 / 2.2)), 1.0);
}
