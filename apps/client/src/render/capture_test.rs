//! Screenshots read by a later frame (`RUSTCRAFT_OPT_SCREENSHOT_NO_WAIT`), on a real device: the frame
//! that copies one does not wait for the GPU, two of them in the same second keep their own file and
//! their own image, and closing or reloading loses none. Without a GPU adapter the tests skip
//! themselves; under `RUSTCRAFT_OPT_REQUIRE=1` that is a failure.

use super::*;

fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    crate::render::upload::tests::gpu_serial();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok();
    let adapter = rc_testdata::need(adapter, "GPU adapter")?;
    Some(pollster::block_on(adapter.request_device(&Default::default())).expect("device"))
}

/// Size of the frames: rows of 12 bytes, padded to 256 in the readback buffer.
const SIZE: (u32, u32) = (3, 2);

/// Submits the copy of a BGRA frame of one colour (`bgra`), like the end of `render`.
fn frame(device: &wgpu::Device, queue: &wgpu::Queue, bgra: [u8; 4]) -> FrameCopy {
    let size = wgpu::Extent3d { width: SIZE.0, height: SIZE.1, depth_or_array_layers: 1 };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("frame"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let layout =
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE.0 * 4), rows_per_image: Some(SIZE.1) };
    let texels = bgra.repeat((SIZE.0 * SIZE.1) as usize);
    queue.write_texture(texture.as_image_copy(), &texels, layout, size);
    let mut enc = device.create_command_encoder(&Default::default());
    let copy = FrameCopy::record(device, &mut enc, &texture);
    queue.submit([enc.finish()]);
    copy
}

fn folder(name: &str) -> PathBuf {
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-{name}-{}", std::process::id())));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Colour of each screenshot of the folder, by file name, once all are written.
fn written(dir: &Path) -> Vec<[u8; 4]> {
    assert!(crate::screenshot::wait_for_writers(std::time::Duration::from_secs(600)));
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).collect();
    files.sort();
    let colour = |file: &PathBuf| {
        let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(file).unwrap()));
        let mut r = dec.read_info().unwrap();
        assert_eq!(r.info().size(), SIZE);
        let mut px = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut px).unwrap();
        let first = px[..4].try_into().unwrap();
        assert!(px.as_chunks::<4>().0.iter().all(|p| *p == first), "{}: not one colour", file.display());
        first
    };
    files.iter().map(colour).collect()
}

/// Two F2 on two frames in a row, before the GPU gave anything back. Naming the file when the key
/// is pressed, as before, gives both the same name: nothing has taken the first one yet.
#[test]
fn two_screenshots_in_flight_keep_their_own_file() {
    let Some((device, queue)) = device() else { return };
    let dir = folder("shots-in-flight");
    let mut shots = ScreenshotsInFlight::default();
    shots.push(dir.clone(), frame(&device, &queue, [10, 20, 30, 0]));
    shots.push(dir.clone(), frame(&device, &queue, [40, 50, 60, 255]));
    // Neither frame waited: nothing is written, both are left to a later frame.
    assert_eq!(shots.0.len(), 2);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    assert!(wait_for_copies(&device));
    shots.collect(&device);
    assert!(shots.0.is_empty());
    assert_eq!(written(&dir), [[30, 20, 10, 255], [60, 50, 40, 255]]);
}

/// Resource reload or closing with a screenshot in flight, and the old path of the switch: the
/// device is waited for and the file is there.
#[test]
fn finishing_loses_no_screenshot() {
    let Some((device, queue)) = device() else { return };
    let dir = folder("shots-finished");
    let mut shots = ScreenshotsInFlight::default();
    shots.push(dir.clone(), frame(&device, &queue, [1, 2, 3, 0]));
    shots.finish(&device);
    assert!(shots.0.is_empty());
    drop((device, queue));
    assert_eq!(written(&dir), [[3, 2, 1, 255]]);
}
