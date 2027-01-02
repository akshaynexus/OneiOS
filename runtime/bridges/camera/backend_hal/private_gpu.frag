#version 300 es
#extension GL_EXT_YUV_target : require
// SPDX-License-Identifier: MIT
precision highp float;
precision highp int;
uniform highp __samplerExternal2DY2YEXT camera;
uniform int frame_height;
uniform mat4 to_full601;
out vec4 packed_value;
vec3 yuv_at(ivec2 p) {
    // Integer camera-image coordinates, no display/crop/rotation transform.
    // The extension generates a draw error for a non-YUV external image.
    return (to_full601 * vec4(texelFetch(camera, p, 0).rgb, 1.0)).xyz;
}
void main() {
    ivec2 pos = ivec2(gl_FragCoord.xy);
    int x = pos.x * 4;
    if (pos.y < frame_height) {
        packed_value = vec4(yuv_at(ivec2(x,pos.y)).r, yuv_at(ivec2(x+1,pos.y)).r,
                            yuv_at(ivec2(x+2,pos.y)).r, yuv_at(ivec2(x+3,pos.y)).r);
    } else {
        int y = (pos.y - frame_height)*2;
        packed_value = vec4(yuv_at(ivec2(x,y)).gb, yuv_at(ivec2(x+2,y)).gb);
    }
}
