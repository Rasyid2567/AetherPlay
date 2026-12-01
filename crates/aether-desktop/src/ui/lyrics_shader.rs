use std::borrow::Cow;

use bytemuck::{Pod, Zeroable};
use iced::mouse;
use iced::wgpu;
use iced::widget::shader::{self, Shader, Viewport};
use iced::{Element, Length, Rectangle};

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct ShaderUniforms {
    time_intensity_res: [f32; 4],
    colors: [[f32; 4]; 4],
}

/// GPU pipeline for the Apple Music-style drifting cover-art mesh background.
pub struct AmbientMeshPipeline {
    render_pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    is_srgb: bool,
}

impl shader::Pipeline for AmbientMeshPipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("aether_ambient_mesh_shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("ambient_mesh.wgsl"))),
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aether_ambient_mesh_uniforms"),
            size: std::mem::size_of::<ShaderUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("aether_ambient_mesh_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("aether_ambient_mesh_bg"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("aether_ambient_mesh_layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let render_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("aether_ambient_mesh_pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        Self {
            render_pipeline,
            uniform_buffer,
            bind_group,
            is_srgb: format.is_srgb(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct AmbientMeshPrimitive {
    time: f32,
    intensity: f32,
    colors: [[f32; 4]; 4],
}

impl shader::Primitive for AmbientMeshPrimitive {
    type Pipeline = AmbientMeshPipeline;

    fn prepare(
        &self,
        pipeline: &mut Self::Pipeline,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        let scale = viewport.scale_factor();
        let mut colors = self.colors;
        colors[0][3] = if pipeline.is_srgb { 1.0 } else { 0.0 };
        let uniforms = ShaderUniforms {
            time_intensity_res: [
                self.time,
                self.intensity,
                (bounds.width * scale).max(1.0),
                (bounds.height * scale).max(1.0),
            ],
            colors,
        };
        queue.write_buffer(&pipeline.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
    }

    fn draw(&self, pipeline: &Self::Pipeline, render_pass: &mut wgpu::RenderPass<'_>) -> bool {
        render_pass.set_pipeline(&pipeline.render_pipeline);
        render_pass.set_bind_group(0, &pipeline.bind_group, &[]);
        render_pass.draw(0..3, 0..1);
        true
    }
}

pub struct AmbientMeshProgram {
    pub time: f32,
    pub intensity: f32,
    pub mesh_colors: [[f32; 3]; 4],
}

impl<Message> shader::Program<Message> for AmbientMeshProgram {
    type State = ();
    type Primitive = AmbientMeshPrimitive;

    fn draw(
        &self,
        _state: &Self::State,
        _cursor: mouse::Cursor,
        _bounds: Rectangle,
    ) -> Self::Primitive {
        let colors = self
            .mesh_colors
            .map(|c| [c[0], c[1], c[2], 1.0]);
        AmbientMeshPrimitive {
            time: self.time,
            intensity: self.intensity,
            colors,
        }
    }
}

pub fn ambient_mesh_view<'a, Message: 'a>(
    time: f32,
    intensity: f32,
    mesh_colors: [[f32; 3]; 4],
) -> Element<'a, Message> {
    Shader::new(AmbientMeshProgram {
        time,
        intensity,
        mesh_colors,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
