//! Zero-copy OpenGL ES 3.0 external video pass (`GL_TEXTURE_EXTERNAL_OES`),
//! adapted directly from Holo Video (`video-rs`) so Android MediaPlayer frames
//! render straight onto Holo Browser's SurfaceView beneath the Holo HUD.

use glow::HasContext;

const GL_TEXTURE_EXTERNAL_OES: u32 = 0x8D65;

const VIDEO_VS: &str = r#"#version 300 es
uniform vec4 u_rect;
uniform vec2 u_screen;
uniform mat4 u_st;
out vec2 v_uv;
void main() {
    vec2 c = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    vec2 p = u_rect.xy + c * u_rect.zw;
    vec4 uv4 = u_st * vec4(c.x, 1.0 - c.y, 0.0, 1.0);
    v_uv = uv4.xy;
    gl_Position = vec4(p.x / u_screen.x * 2.0 - 1.0, 1.0 - p.y / u_screen.y * 2.0, 0.0, 1.0);
}"#;

const VIDEO_FS: &str = r#"#version 300 es
#extension GL_OES_EGL_image_external_essl3 : require
precision highp float;
in vec2 v_uv;
uniform samplerExternalOES u_tex;
out vec4 o;
void main() {
    o = vec4(texture(u_tex, v_uv).rgb, 1.0);
}"#;

pub struct VideoPass {
    program: glow::Program,
    vao: glow::VertexArray,
    tex: glow::Texture,
    tex_id: u32,
    u_rect: Option<glow::UniformLocation>,
    u_screen: Option<glow::UniformLocation>,
    u_st: Option<glow::UniformLocation>,
}

impl VideoPass {
    pub fn new(gl: &glow::Context) -> Self {
        unsafe {
            let program = gl.create_program().expect("video program");
            for (kind, src) in [(glow::VERTEX_SHADER, VIDEO_VS), (glow::FRAGMENT_SHADER, VIDEO_FS)] {
                let sh = gl.create_shader(kind).expect("video shader");
                gl.shader_source(sh, src);
                gl.compile_shader(sh);
                if !gl.get_shader_compile_status(sh) {
                    log::error!("video shader: {}", gl.get_shader_info_log(sh));
                }
                gl.attach_shader(program, sh);
                gl.delete_shader(sh);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                log::error!("video link: {}", gl.get_program_info_log(program));
            }
            gl.use_program(Some(program));
            gl.uniform_1_i32(gl.get_uniform_location(program, "u_tex").as_ref(), 0);

            let vao = gl.create_vertex_array().expect("video vao");
            let tex = gl.create_texture().expect("video oes tex");
            let tex_id = tex.0.get();
            gl.bind_texture(GL_TEXTURE_EXTERNAL_OES, Some(tex));
            gl.tex_parameter_i32(GL_TEXTURE_EXTERNAL_OES, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(GL_TEXTURE_EXTERNAL_OES, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(GL_TEXTURE_EXTERNAL_OES, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(GL_TEXTURE_EXTERNAL_OES, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);

            VideoPass {
                u_rect: gl.get_uniform_location(program, "u_rect"),
                u_screen: gl.get_uniform_location(program, "u_screen"),
                u_st: gl.get_uniform_location(program, "u_st"),
                program,
                vao,
                tex,
                tex_id,
            }
        }
    }

    pub fn tex_id(&self) -> u32 {
        self.tex_id
    }

    pub fn draw(&self, gl: &glow::Context, rect: [f32; 4], screen: (i32, i32), st_matrix: &[f32; 16]) {
        unsafe {
            gl.viewport(0, 0, screen.0, screen.1);
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.disable(glow::BLEND);
            gl.use_program(Some(self.program));
            gl.uniform_4_f32(self.u_rect.as_ref(), rect[0], rect[1], rect[2], rect[3]);
            gl.uniform_2_f32(self.u_screen.as_ref(), screen.0 as f32, screen.1 as f32);
            gl.uniform_matrix_4_f32_slice(self.u_st.as_ref(), false, st_matrix);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(GL_TEXTURE_EXTERNAL_OES, Some(self.tex));
            gl.bind_vertex_array(Some(self.vao));
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
    }
}
