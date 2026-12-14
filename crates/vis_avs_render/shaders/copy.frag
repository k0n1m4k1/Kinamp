#version 450
// Pasada final sin efecto (cuando no hay FXAA): copia la escena a la imagen de salida con
// alfa opaco (la escena usa el alfa como memoria; véase fx/common.glsl).
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 color;

layout(set = 0, binding = 0) uniform texture2D src;
layout(set = 0, binding = 1) uniform sampler smp;
layout(push_constant) uniform Post {
    vec4 p;
    vec4 q; // letra: (opacidad, ancho usado del mapa, 0, 0)
} pc;

// @lyric

void main() {
    color = vec4(lyric_over(texture(sampler2D(src, smp), uv).rgb), 1.0);
}
