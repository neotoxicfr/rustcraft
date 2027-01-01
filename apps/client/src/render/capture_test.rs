//! Screenshots read by a later frame (`RUSTCRAFT_OPT_SCREENSHOT_NO_WAIT`), on a real device: the frame
//! that copies one does not wait for the GPU, two of them in the same second keep their own file and
//! their own image, and closing or reloading loses none. No test depends on the speed of the GPU. Without a GPU adapter the tests skip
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

/// Submits the copies asked for of a BGRA frame of one colour (`bgra`), like the end of `render`.
fn frame_for(
    asked: &mut Vec<CaptureTo>,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    bgra: [u8; 4],
) -> Vec<(CaptureTo, FrameCopy)> {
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
        texture_binding_view_dimension: None,
    });
    let layout =
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE.0 * 4), rows_per_image: Some(SIZE.1) };
    let texels = bgra.repeat((SIZE.0 * SIZE.1) as usize);
    queue.write_texture(texture.as_image_copy(), &texels, layout, size);
    let mut enc = device.create_command_encoder(&Default::default());
    let copies = FrameCopy::record_all(asked, device, &mut enc, &texture);
    queue.submit([enc.finish()]);
    copies
}

/// The copy of a frame captured once.
fn frame(device: &wgpu::Device, queue: &wgpu::Queue, bgra: [u8; 4]) -> FrameCopy {
    let mut asked = vec![CaptureTo::Screenshot(PathBuf::new())];
    frame_for(&mut asked, device, queue, bgra).pop().expect("one copy").1
}

/// Waits for the GPU as long as it takes: on a loaded machine the limit of the game would fail a
/// test without any defect.
fn wait_for_gpu(device: &wgpu::Device) {
    device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).expect("device lost");
}

fn folder(name: &str) -> PathBuf {
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-{name}-{}", std::process::id())));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Colour of the image, which must be whole.
fn colour(file: &Path) -> [u8; 4] {
    let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(file).unwrap()));
    let mut r = dec.read_info().unwrap();
    assert_eq!(r.info().size(), SIZE);
    let mut px = vec![0; r.output_buffer_size().unwrap()];
    r.next_frame(&mut px).unwrap();
    let first = px[..4].try_into().unwrap();
    assert!(px.as_chunks::<4>().0.iter().all(|p| *p == first), "{}: not one colour", file.display());
    first
}

/// Colour of each screenshot of the folder, by file name, once all are written.
fn written(dir: &Path) -> Vec<[u8; 4]> {
    // The limit only matters if a writer never ends.
    assert!(crate::screenshot::wait_for_writers(Duration::from_secs(600)));
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).collect();
    files.sort();
    files.iter().map(|f| colour(f)).collect()
}

/// The frame of an F2 press leaves its screenshot in flight, nothing written: it did not wait for
/// the GPU. With the switch at 0 the same call only returns once the file is taken.
#[test]
fn only_the_old_path_waits_for_the_gpu() {
    let Some((device, queue)) = device() else { return };
    let dir = folder("shots-no-wait");
    let mut shots = ScreenshotsInFlight::default();
    shots.deliver(dir.clone(), frame(&device, &queue, [10, 20, 30, 0]), &device, true, None);
    assert_eq!(shots.0.len(), 1, "the frame of the key press waited for its screenshot");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);

    let dir = folder("shots-wait");
    let mut shots = ScreenshotsInFlight::default();
    shots.deliver(dir.clone(), frame(&device, &queue, [10, 20, 30, 0]), &device, false, None);
    assert!(shots.0.is_empty(), "the old path left its screenshot to a later frame");
    assert_eq!(written(&dir), [[30, 20, 10, 255]]);
}

/// Two F2 before the same frame (a slow one): two files of that frame, like in the game. Only the
/// last request used to be kept.
#[test]
fn two_presses_before_one_frame_give_two_files() {
    let Some((device, queue)) = device() else { return };
    let dir = folder("shots-same-frame");
    let mut asked = vec![CaptureTo::Screenshot(dir.clone()), CaptureTo::Screenshot(dir.clone())];
    let mut shots = ScreenshotsInFlight::default();
    for (to, copy) in frame_for(&mut asked, &device, &queue, [10, 20, 30, 0]) {
        let CaptureTo::Screenshot(folder) = to else { panic!("a screenshot was asked for") };
        shots.deliver(folder, copy, &device, true, None);
    }
    assert!(asked.is_empty(), "the next frame would be captured again");
    shots.finish(&device, None);
    assert_eq!(written(&dir), [[30, 20, 10, 255]; 2]);
}

/// The client may quit on the frame after the capture of a test script: its PNG is whole as soon as
/// the frame that takes it goes on. It used to be left to the writer thread.
#[test]
fn a_script_capture_is_whole_when_its_frame_goes_on() {
    let Some((device, queue)) = device() else { return };
    let file = folder("script-capture").join("frame.png");
    write_capture_file(&device, file.clone(), frame(&device, &queue, [10, 20, 30, 0]), None);
    assert_eq!(colour(&file), [30, 20, 10, 255]);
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
    wait_for_gpu(&device);
    shots.collect(&device);
    assert!(shots.0.is_empty());
    assert_eq!(written(&dir), [[30, 20, 10, 255], [60, 50, 40, 255]]);
}

/// Resource reload or closing with a screenshot in flight: the device is waited for and the file is
/// there.
#[test]
fn finishing_loses_no_screenshot() {
    let Some((device, queue)) = device() else { return };
    let dir = folder("shots-finished");
    let mut shots = ScreenshotsInFlight::default();
    shots.push(dir.clone(), frame(&device, &queue, [1, 2, 3, 0]));
    shots.finish(&device, None);
    assert!(shots.0.is_empty());
    drop((device, queue));
    assert_eq!(written(&dir), [[3, 2, 1, 255]]);
}
