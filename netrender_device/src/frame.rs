pub(crate) fn create_encoder(device: &wgpu::Device, label: &str) -> wgpu::CommandEncoder {
    device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) })
}

pub(crate) fn submit(queue: &wgpu::Queue, encoder: wgpu::CommandEncoder) {
    let _ = submit_index(queue, encoder);
}

pub(crate) fn submit_index(
    queue: &wgpu::Queue,
    encoder: wgpu::CommandEncoder,
) -> wgpu::SubmissionIndex {
    queue.submit([encoder.finish()])
}
