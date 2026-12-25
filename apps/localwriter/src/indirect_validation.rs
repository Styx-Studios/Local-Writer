//! What Intel Macs leave out of the graphics instance. The rest of the graphics (the backends, the
//! shader compiler, the second start) is `craft_platform::graphics::Launch`'s.

use eframe::{NativeOptions, egui_wgpu::WgpuSetup, wgpu::InstanceFlags};

/// wgpu compiles its indirect-call validation compute shaders inside `request_device`. On old
/// Intel Macs (HD Graphics 5000 on Big Sur, #2652) Metal's Intel
/// compiler aborts on them, the device is lost and eframe exits before the window opens. LocalWriter
/// issues no indirect draws or dispatches, so Intel Macs skip them; every other GPU keeps wgpu's
/// default. Same fix as PhotoCraft's storytold/PhotoCraft#3171.
pub fn skips_indirect_validation(macos: bool, intel: bool) -> bool {
    macos && intel
}

/// Leaves wgpu's indirect-call validation out of the instance eframe creates when `skip`.
/// `WGPU_VALIDATION_INDIRECT_CALL=1` still turns it back on.
pub fn configure_indirect_validation(options: &mut NativeOptions, skip: bool) {
    if !skip {
        return;
    }
    if let WgpuSetup::CreateNew(create) = &mut options.wgpu_options.wgpu_setup {
        create.instance_descriptor.flags = create.instance_descriptor.flags.difference(InstanceFlags::VALIDATION_INDIRECT_CALL).with_env();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intel_macs_skip_the_indirect_validation_shaders() {
        // #2652: Metal's Intel compiler aborted on them, losing the device before the window opened.
        assert!(skips_indirect_validation(true, true));
        // Apple silicon, Windows and Linux keep wgpu's validation.
        for (macos, intel) in [(true, false), (false, true), (false, false)] {
            assert!(!skips_indirect_validation(macos, intel), "macos={macos} intel={intel}");
        }
        let mut options = NativeOptions::default();
        let WgpuSetup::CreateNew(before) = &options.wgpu_options.wgpu_setup else {
            panic!("default native options must create a wgpu instance");
        };
        let before = before.instance_descriptor.flags;
        configure_indirect_validation(&mut options, false);
        let WgpuSetup::CreateNew(create) = &options.wgpu_options.wgpu_setup else {
            panic!("default native options must create a wgpu instance");
        };
        assert_eq!(create.instance_descriptor.flags, before, "flags untouched when not skipping");
        if std::env::var_os("WGPU_VALIDATION_INDIRECT_CALL").is_none() {
            configure_indirect_validation(&mut options, true);
            let WgpuSetup::CreateNew(create) = &options.wgpu_options.wgpu_setup else {
                panic!("default native options must create a wgpu instance");
            };
            assert!(!create.instance_descriptor.flags.contains(InstanceFlags::VALIDATION_INDIRECT_CALL));
        }
    }
}
