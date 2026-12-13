use std::{
    cell::RefCell,
    ffi::{
        CStr,
        CString,
        c_char,
    },
    mem::ManuallyDrop,
    ptr,
    rc::{
        Rc,
        Weak,
    },
};

use ash::{
    Device,
    Entry,
    Instance,
    khr::{
        surface::Instance as InstanceSurfaceFns,
        swapchain::Device as DeviceSwapchainFns,
    },
    vk::{
        API_VERSION_1_0,
        ApplicationInfo,
        ColorSpaceKHR,
        CompositeAlphaFlagsKHR,
        DeviceCreateInfo,
        DeviceQueueCreateInfo,
        Extent2D,
        Fence,
        FenceCreateInfo,
        Format,
        Handle,
        Image,
        ImageUsageFlags,
        InstanceCreateInfo,
        KHR_SWAPCHAIN_NAME,
        PhysicalDevice,
        PhysicalDeviceFeatures,
        PhysicalDeviceType,
        PresentInfoKHR,
        PresentModeKHR,
        Queue,
        QueueFlags,
        Semaphore,
        SemaphoreCreateInfo,
        SharingMode,
        SurfaceCapabilitiesKHR,
        SurfaceKHR,
        SurfaceTransformFlagsKHR,
        SwapchainCreateInfoKHR,
        SwapchainKHR,
        api_version_major,
        api_version_minor,
        api_version_patch,
        make_api_version,
    },
};
use ash_window::enumerate_required_extensions;
use freya_engine::prelude::{
    ColorType,
    DirectContext,
    Surface as SkiaSurface,
    SurfaceOrigin,
    backend_render_targets,
    direct_contexts,
    gpu::{
        ContextOptions,
        FlushInfo,
        MutableTextureState,
        SemaphoresSubmitted,
        SyncCpu,
        backend_semaphores,
    },
    vk,
};
use raw_window_handle::{
    HasDisplayHandle,
    HasWindowHandle,
    RawDisplayHandle,
};
use rustc_hash::FxHashMap;
use winit::{
    dpi::PhysicalSize,
    event_loop::ActiveEventLoop,
    window::{
        Window,
        WindowAttributes,
    },
};

use crate::{
    config::GpuPreference,
    drivers::{
        DriverError,
        surface::wrap_render_target,
    },
};

/// Vulkan device extensions used by Skia.
const DEVICE_EXTENSIONS: &[&CStr] = &[KHR_SWAPCHAIN_NAME];
const ACQUIRE_TIMEOUT_NS: u64 = 50_000_000;

// Budget unlocked Ganesh resources; in-flight resources may exceed this limit.
const VULKAN_RESOURCE_CACHE_BYTES: usize = 32 * 1024 * 1024;

/// DRM device major and minor numbers.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DrmDevice(pub u32, pub u32);

/// Weak references to Vulkan contexts shared by GPU selection policy.
#[derive(Default)]
pub struct SharedVulkan {
    contexts: FxHashMap<GpuPreference, Weak<VulkanInner>>,
    #[cfg(target_os = "linux")]
    compositor_device: std::cell::OnceCell<Option<DrmDevice>>,
}

impl SharedVulkan {
    /// Get or create the shared context and window surface.
    fn acquire(
        &mut self,
        window: &dyn Window,
        gpu_resource_cache_limit: usize,
        gpu_preference: GpuPreference,
    ) -> Result<(Rc<VulkanInner>, SurfaceKHR), Box<dyn std::error::Error>> {
        if let Some(inner) = self.contexts.get(&gpu_preference).and_then(Weak::upgrade) {
            let surface = inner.create_presentable_surface(window)?;
            tracing::info!(gpu = %inner.gpu_name, "Reusing Vulkan GPU context");
            return Ok((inner, surface));
        }

        #[cfg(target_os = "linux")]
        let compositor_device = if gpu_preference == GpuPreference::Auto
            && matches!(
                window.display_handle()?.as_raw(),
                RawDisplayHandle::Wayland(_)
            ) {
            Some(
                self.compositor_device
                    .get_or_init(|| crate::drivers::wayland_gpu::preferred_device(window))
                    .ok_or("Wayland's preferred GPU is unavailable, trying OpenGL")?,
            )
        } else {
            None
        };
        #[cfg(not(target_os = "linux"))]
        let compositor_device = None;

        tracing::info!(?gpu_preference, ?compositor_device, "Selecting Vulkan GPU");

        let (inner, surface) = VulkanInner::new(
            window,
            gpu_resource_cache_limit,
            gpu_preference,
            compositor_device,
        )?;
        self.contexts.insert(gpu_preference, Rc::downgrade(&inner));

        Ok((inner, surface))
    }
}

/// Shared Vulkan and Skia state.
struct VulkanInner {
    entry: Entry,
    instance: Instance,
    surface_fns: InstanceSurfaceFns,
    swapchain_fns: DeviceSwapchainFns,
    physical_device: PhysicalDevice,
    queue_family_index: u32,
    device: Device,
    queue: Queue,
    gr_context: RefCell<ManuallyDrop<DirectContext>>,
    gpu_name: String,
}

impl Drop for VulkanInner {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            // Drop Skia before the Vulkan device.
            ManuallyDrop::drop(self.gr_context.get_mut());
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}

impl VulkanInner {
    /// Create shared Vulkan and Skia state.
    fn new(
        window: &dyn Window,
        gpu_resource_cache_limit: usize,
        gpu_preference: GpuPreference,
        compositor_device: Option<DrmDevice>,
    ) -> Result<(Rc<Self>, SurfaceKHR), Box<dyn std::error::Error>> {
        let entry = unsafe { Entry::load()? };

        // Use the Vulkan loader's API version for Skia.
        let api_version =
            unsafe { entry.try_enumerate_instance_version() }?.unwrap_or(API_VERSION_1_0);
        if compositor_device.is_some() && api_version < ash::vk::API_VERSION_1_1 {
            return Err("Matching Wayland's GPU requires Vulkan 1.1".into());
        }

        let display_handle = window.display_handle()?.as_raw();
        let window_handle = window.window_handle()?.as_raw();
        let instance_extensions = enumerate_required_extensions(display_handle)?;
        let instance = create_instance(&entry, instance_extensions, api_version)?;
        let surface_fns = InstanceSurfaceFns::new(&entry, &instance);
        let surface = match unsafe {
            ash_window::create_surface(&entry, &instance, display_handle, window_handle, None)
        } {
            Ok(surface) => surface,
            Err(error) => {
                unsafe { instance.destroy_instance(None) };
                return Err(error.into());
            }
        };

        let (physical_device, queue_family_index, gpu_name) = match pick_physical_device(
            &instance,
            &surface_fns,
            surface,
            gpu_preference,
            compositor_device,
        ) {
            Ok(device) => device,
            Err(error) => {
                unsafe {
                    surface_fns.destroy_surface(surface, None);
                    instance.destroy_instance(None);
                }
                return Err(error);
            }
        };

        let (device, queue) =
            match create_logical_device(&instance, physical_device, queue_family_index) {
                Ok(created) => created,
                Err(error) => {
                    unsafe {
                        surface_fns.destroy_surface(surface, None);
                        instance.destroy_instance(None);
                    }
                    return Err(error);
                }
            };

        // PEERSUS PATCH: the picked device can support a lower API version than the loader.
        // SAFETY: this physical device was enumerated from this live instance.
        let supported_api =
            unsafe { instance.get_physical_device_properties(physical_device) }.api_version;
        let gr_context = match create_gr_context(
            &entry,
            &instance,
            physical_device,
            &device,
            queue,
            queue_family_index,
            gpu_resource_cache_limit,
            instance_extensions,
            api_version.min(supported_api),
        ) {
            Ok(context) => context,
            Err(error) => {
                unsafe {
                    device.destroy_device(None);
                    surface_fns.destroy_surface(surface, None);
                    instance.destroy_instance(None);
                }
                return Err(error);
            }
        };

        let swapchain_fns = DeviceSwapchainFns::new(&instance, &device);

        let inner = Rc::new(Self {
            entry,
            instance,
            surface_fns,
            swapchain_fns,
            physical_device,
            queue_family_index,
            device,
            queue,
            gr_context: RefCell::new(ManuallyDrop::new(gr_context)),
            gpu_name,
        });

        Ok((inner, surface))
    }

    /// Create a presentable window surface.
    fn create_presentable_surface(
        &self,
        window: &dyn Window,
    ) -> Result<SurfaceKHR, Box<dyn std::error::Error>> {
        let surface = self.create_surface(window)?;
        // SAFETY: the surface was created by this instance and is not yet used by a swapchain.
        let supported = unsafe {
            self.surface_fns.get_physical_device_surface_support(
                self.physical_device,
                self.queue_family_index,
                surface,
            )
        };
        match supported {
            Ok(true) => Ok(surface),
            other => {
                // SAFETY: no swapchain was created for this surface.
                unsafe { self.surface_fns.destroy_surface(surface, None) };
                other?;
                Err("the shared Vulkan device cannot present to this window".into())
            }
        }
    }

    fn create_surface(
        &self,
        window: &dyn Window,
    ) -> Result<SurfaceKHR, Box<dyn std::error::Error>> {
        Ok(unsafe {
            ash_window::create_surface(
                &self.entry,
                &self.instance,
                window.display_handle()?.as_raw(),
                window.window_handle()?.as_raw(),
                None,
            )?
        })
    }
}

/// Graphics driver using Vulkan.
pub struct VulkanDriver {
    shared: Rc<VulkanInner>,
    surface: SurfaceKHR,
    swapchain: SwapchainKHR,
    swapchain_images: Vec<Image>,
    swapchain_extent: Extent2D,
    swapchain_format: Format,
    #[cfg(target_os = "android")]
    swapchain_window_size: PhysicalSize<u32>,
    swapchain_needs_rebuild: bool,
    transparent: bool,
    wayland: bool,
    /// Present wait semaphores indexed by swapchain image.
    present_ready: Vec<Semaphore>,
    present_layout: MutableTextureState,
    acquire_fence: Fence,
    gpu_cache_purged: bool,
}

impl Drop for VulkanDriver {
    fn drop(&mut self) {
        // Flush pending Skia work.
        if let Err(error) = self.shared.gr_context.borrow_mut().flush_and_submit() {
            tracing::error!(
                ?error,
                "Failed to submit Vulkan rendering commands during teardown"
            );
        }
        let device = &self.shared.device;
        // SAFETY: this event thread owns the driver, and the device is live
        // through `shared`. Finish its work before destroying window resources.
        unsafe {
            // Wait only when giving up the native surface, never to pace ordinary frames.
            let _ = device.device_wait_idle();
            for semaphore in &self.present_ready {
                device.destroy_semaphore(*semaphore, None);
            }
            device.destroy_fence(self.acquire_fence, None);
            self.shared
                .swapchain_fns
                .destroy_swapchain(self.swapchain, None);
            self.shared.surface_fns.destroy_surface(self.surface, None);
        }
        #[cfg(target_os = "android")]
        self.shared.gr_context.borrow_mut().free_gpu_resources();
    }
}

impl VulkanDriver {
    pub(crate) fn gpu_device(&self) -> Weak<dyn std::any::Any> {
        let device = Rc::downgrade(&self.shared);
        device
    }

    pub fn resource_cache_usage(&self) -> (usize, usize) {
        let gr_context = self.shared.gr_context.borrow();
        let usage = gr_context.resource_cache_usage();
        (usage.resource_bytes, gr_context.resource_cache_limit())
    }

    pub fn new(
        event_loop: &dyn ActiveEventLoop,
        window_attributes: WindowAttributes,
        gpu_resource_cache_limit: usize,
        gpu_preference: GpuPreference,
        shared_context: &mut SharedVulkan,
    ) -> Result<(Self, Box<dyn Window>), Box<dyn std::error::Error>> {
        let transparent = window_attributes.transparent();
        let window = event_loop.create_window(window_attributes)?;

        let wayland = matches!(
            window.display_handle()?.as_raw(),
            RawDisplayHandle::Wayland(_)
        );
        let size = window.surface_size();
        let (shared, surface) =
            shared_context.acquire(window.as_ref(), gpu_resource_cache_limit, gpu_preference)?;

        // Initialize handles for partial cleanup.
        let mut driver = Self {
            shared,
            surface,
            swapchain: SwapchainKHR::null(),
            swapchain_images: Vec::new(),
            swapchain_extent: Extent2D::default(),
            swapchain_format: Format::UNDEFINED,
            #[cfg(target_os = "android")]
            swapchain_window_size: size,
            swapchain_needs_rebuild: true,
            transparent,
            wayland,
            present_ready: Vec::new(),
            present_layout: vk::mutable_texture_states::new_vulkan(
                vk::ImageLayout::PRESENT_SRC_KHR,
                ash::vk::QUEUE_FAMILY_IGNORED,
            ),
            acquire_fence: Fence::null(),
            gpu_cache_purged: false,
        };

        if let Some((swapchain, images, extent, format)) = create_swapchain(
            &driver.shared,
            surface,
            size,
            SwapchainKHR::null(),
            transparent,
            wayland,
        )? {
            driver.swapchain = swapchain;
            driver.swapchain_images = images;
            driver.swapchain_extent = extent;
            driver.swapchain_format = format;
            driver.swapchain_needs_rebuild = false;
            driver.present_ready =
                create_semaphores(&driver.shared.device, driver.swapchain_images.len())?;
        }

        // SAFETY: the driver owns this device reference and the new fence is idle.
        driver.acquire_fence = unsafe {
            driver
                .shared
                .device
                .create_fence(&FenceCreateInfo::default(), None)?
        };

        Ok((driver, window))
    }

    pub(crate) fn is_hardware(&self) -> bool {
        // SAFETY: both the physical device and its instance belong to the live shared context.
        let properties = unsafe {
            self.shared.instance.get_physical_device_properties(self.shared.physical_device)
        };
        matches!(properties.device_type,
            PhysicalDeviceType::INTEGRATED_GPU | PhysicalDeviceType::DISCRETE_GPU | PhysicalDeviceType::VIRTUAL_GPU)
    }


    /// Return the GPU name.
    pub(crate) fn gpu_name(&self) -> &str {
        &self.shared.gpu_name
    }

    fn recreate_swapchain(&mut self, size: PhysicalSize<u32>) -> Result<(), DriverError> {
        // SAFETY: this event thread owns the device submissions. Retire queued work
        // before replacing the swapchain and destroying its present semaphores.
        unsafe {
            self.shared
                .device
                .device_wait_idle()
                .map_err(Self::vulkan_to_driver_error)?;
        }
        let old_swapchain = self.swapchain;
        let Some((swapchain, swapchain_images, swapchain_extent, swapchain_format)) = create_swapchain(
            &self.shared,
            self.surface,
            size,
            old_swapchain,
            self.transparent,
            self.wayland,
        )
        .map_err(|error| {
            tracing::error!("Failed to recreate Vulkan swapchain: {error}");
            DriverError::DeviceLost
        })?
        else {
            self.swapchain_needs_rebuild = true;
            return Ok(());
        };
        self.swapchain_needs_rebuild = false;
        self.swapchain = swapchain;
        self.swapchain_images = swapchain_images;
        self.swapchain_extent = swapchain_extent;
        self.swapchain_format = swapchain_format;
        #[cfg(target_os = "android")]
        {
            self.swapchain_window_size = size;
        }
        // SAFETY: the device is idle and the old image resources are no longer in use.
        unsafe {
            self.shared
                .swapchain_fns
                .destroy_swapchain(old_swapchain, None);
            for semaphore in self.present_ready.drain(..) {
                self.shared.device.destroy_semaphore(semaphore, None);
            }
        }
        self.present_ready = create_semaphores(&self.shared.device, self.swapchain_images.len())
            .map_err(|error| {
                tracing::error!("Failed to create Vulkan present semaphores: {error}");
                DriverError::DeviceLost
            })?;
        Ok(())
    }

    pub fn present(
        &mut self,
        size: PhysicalSize<u32>,
        window: &dyn Window,
        render: impl FnOnce(&mut SkiaSurface),
    ) -> Result<bool, DriverError> {
        #[cfg(target_os = "windows")]
        if window.is_minimized() == Some(true) {
            self.swapchain_needs_rebuild = true;
            return Ok(false);
        }
        if size.width == 0 || size.height == 0 {
            self.swapchain_needs_rebuild = true;
            return Ok(false);
        }
        // PEERSUS PATCH: WSI may still describe its last buffer. Compare the live
        // physical window size on every Android frame, independently of resize events.
        #[cfg(target_os = "android")]
        if size != self.swapchain_window_size {
            self.swapchain_needs_rebuild = true;
        }
        if self.swapchain_needs_rebuild {
            self.recreate_swapchain(size)?;
            if self.swapchain_needs_rebuild {
                return Ok(false);
            }
        }

        // SAFETY: the swapchain is live and the idle acquire fence belongs to its device.
        let (image_index, acquire_suboptimal) = match unsafe {
            self.shared.swapchain_fns.acquire_next_image(
                self.swapchain,
                ACQUIRE_TIMEOUT_NS,
                Semaphore::null(),
                self.acquire_fence,
            )
        } {
            Ok(acquired) => acquired,
            Err(ash::vk::Result::TIMEOUT | ash::vk::Result::NOT_READY) => {
                window.request_redraw();
                return Ok(false);
            }
            Err(ash::vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                self.swapchain_needs_rebuild = true;
                window.request_redraw();
                return Ok(false);
            }
            Err(ash::vk::Result::ERROR_SURFACE_LOST_KHR) => {
                self.recreate_surface(window)?;
                window.request_redraw();
                return Ok(false);
            }
            Err(error) => match Self::vulkan_to_driver_error(error) {
                DriverError::OutOfMemory if !self.gpu_cache_purged => {
                    tracing::warn!("Vulkan out of memory acquiring image, purging GPU cache");
                    self.shared.gr_context.borrow_mut().free_gpu_resources();
                    self.gpu_cache_purged = true;
                    window.request_redraw();
                    return Ok(false);
                }
                driver_error => return Err(driver_error),
            },
        };

        self.gpu_cache_purged = false;

        // Fence completion permits rendering and reuse of this image's present semaphore.
        let acquire_fences = [self.acquire_fence];
        let device = &self.shared.device;
        // SAFETY: acquire associated this driver-owned fence with this WSI image.
        // Waiting for that same image makes its present semaphore reusable.
        unsafe {
            device
                .wait_for_fences(&acquire_fences, true, u64::MAX)
                .map_err(Self::vulkan_to_driver_error)?;
            device
                .reset_fences(&acquire_fences)
                .map_err(Self::vulkan_to_driver_error)?;
        }

        let image = self.swapchain_images[image_index as usize];
        let present_ready = self.present_ready[image_index as usize];
        let (format, color_type) = match self.swapchain_format {
            Format::B8G8R8A8_UNORM => (vk::Format::B8G8R8A8_UNORM, ColorType::BGRA8888),
            Format::R8G8B8A8_UNORM => (vk::Format::R8G8B8A8_UNORM, ColorType::RGBA8888),
            _ => return Err(DriverError::DeviceLost),
        };

        let alloc = vk::Alloc::default();
        let sk_image_info = unsafe {
            vk::ImageInfo::new(
                image.as_raw() as _,
                alloc,
                vk::ImageTiling::OPTIMAL,
                vk::ImageLayout::UNDEFINED,
                format,
                1,
                None,
                None,
                None,
                vk::SharingMode::EXCLUSIVE,
            )
        };
        let render_target = backend_render_targets::make_vk(
            (
                self.swapchain_extent.width as i32,
                self.swapchain_extent.height as i32,
            ),
            &sk_image_info,
        );

        let mut surface = wrap_render_target(
            &mut self.shared.gr_context.borrow_mut(),
            &render_target,
            SurfaceOrigin::TopLeft,
            color_type,
        )
        .ok_or(DriverError::DeviceLost)?;

        render(&mut surface);

        window.pre_present_notify();

        {
            // Skia tracks the last layout, which a readback may have changed.
            // Let the same flush transition the image and signal its semaphore.
            // SAFETY: reacquiring and waiting for this image ended its previous present wait.
            let mut semaphores =
                [unsafe { backend_semaphores::make_vk(present_ready.as_raw() as _) }];
            let mut flush = FlushInfo::default();
            // SAFETY: the slice outlives the flush that can write through it.
            unsafe { flush.set_signal_semaphores(&mut semaphores) };
            let mut context = self.shared.gr_context.borrow_mut();
            let flushed = context
                .flush_surface_with_texture_state(&mut surface, &flush, Some(&self.present_layout))
                .map_err(|error| {
                    tracing::error!(?error, "Failed to submit Vulkan rendering commands");
                    DriverError::DeviceLost
                })?;
            if flushed != SemaphoresSubmitted::Yes || !context.submit(SyncCpu::No) {
                return Err(DriverError::DeviceLost);
            }
        }

        let wait_semaphores = [present_ready];
        let swapchains = [self.swapchain];
        let image_indices = [image_index];
        let present_info = PresentInfoKHR::default()
            .wait_semaphores(&wait_semaphores)
            .swapchains(&swapchains)
            .image_indices(&image_indices);

        let result = unsafe {
            self.shared
                .swapchain_fns
                .queue_present(self.shared.queue, &present_info)
        };

        drop(surface);

        match result {
            Ok(present_suboptimal) => {
                // Android can report suboptimal for the intentional identity transform.
                // Its live window size, not this hint, determines whether to rebuild.
                self.swapchain_needs_rebuild =
                    !cfg!(target_os = "android") && (acquire_suboptimal || present_suboptimal);
                Ok(true)
            }
            Err(ash::vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                self.swapchain_needs_rebuild = true;
                window.request_redraw();
                Ok(false)
            }
            Err(ash::vk::Result::ERROR_SURFACE_LOST_KHR) => {
                self.recreate_surface(window)?;
                window.request_redraw();
                Ok(false)
            }
            Err(error) => Err(Self::vulkan_to_driver_error(error)),
        }
    }

    /// Recreate the surface after it was lost.
    fn recreate_surface(&mut self, window: &dyn Window) -> Result<(), DriverError> {
        // SAFETY: the window resources belong to this driver and are released only after the device is idle.
        unsafe {
            self.shared
                .device
                .device_wait_idle()
                .map_err(Self::vulkan_to_driver_error)?;
            for semaphore in self.present_ready.drain(..) {
                self.shared.device.destroy_semaphore(semaphore, None);
            }
            self.shared
                .swapchain_fns
                .destroy_swapchain(self.swapchain, None);
            self.shared.surface_fns.destroy_surface(self.surface, None);
        }
        // Initialize handles for partial cleanup.
        self.swapchain = SwapchainKHR::null();
        self.surface = SurfaceKHR::null();

        self.surface = self.shared.create_surface(window).map_err(|error| {
            tracing::error!("Failed to recreate the Vulkan surface: {error}");
            DriverError::DeviceLost
        })?;

        self.swapchain_needs_rebuild = true;
        Ok(())
    }

    pub fn resize(&mut self, _size: PhysicalSize<u32>) {
        #[cfg(target_os = "android")]
        if self.swapchain_window_size == _size {
            return;
        }
        self.swapchain_needs_rebuild = true;
    }

    /// Map Vulkan errors to driver errors.
    fn vulkan_to_driver_error(error: ash::vk::Result) -> DriverError {
        match error {
            ash::vk::Result::ERROR_OUT_OF_DEVICE_MEMORY
            | ash::vk::Result::ERROR_OUT_OF_HOST_MEMORY => DriverError::OutOfMemory,
            ash::vk::Result::ERROR_DEVICE_LOST => DriverError::DeviceLost,
            other => {
                tracing::error!("Unexpected Vulkan error, treating as device loss: {other:?}");
                DriverError::DeviceLost
            }
        }
    }
}

fn create_instance(
    entry: &Entry,
    extension_names: &[*const c_char],
    api_version: u32,
) -> Result<Instance, Box<dyn std::error::Error>> {
    let app_name = CString::new("AnyRender")?;
    let engine_name = CString::new("No Engine")?;
    let app_info = ApplicationInfo::default()
        .application_name(&app_name)
        .application_version(make_api_version(0, 1, 0, 0))
        .engine_name(&engine_name)
        .engine_version(make_api_version(0, 1, 0, 0))
        .api_version(api_version);

    let create_info = InstanceCreateInfo::default()
        .application_info(&app_info)
        .enabled_extension_names(extension_names);

    Ok(unsafe { entry.create_instance(&create_info, None)? })
}

fn pick_physical_device(
    instance: &Instance,
    surface_fns: &InstanceSurfaceFns,
    surface: SurfaceKHR,
    gpu_preference: GpuPreference,
    compositor_device: Option<DrmDevice>,
) -> Result<(PhysicalDevice, u32, String), Box<dyn std::error::Error>> {
    let prefer_discrete = gpu_preference == GpuPreference::Discrete;
    let devices = unsafe { instance.enumerate_physical_devices()? };
    devices
        .into_iter()
        .filter_map(|physical_device| {
            let properties = unsafe { instance.get_physical_device_properties(physical_device) };
            let gpu_name = properties.device_name_as_c_str().unwrap_or(c"Unknown GPU");
            tracing::info!(
                gpu = ?gpu_name,
                device_type = ?properties.device_type,
                "Considering Vulkan GPU"
            );

            let rank = match properties.device_type {
                PhysicalDeviceType::INTEGRATED_GPU => if prefer_discrete { 1 } else { 0 },
                PhysicalDeviceType::DISCRETE_GPU => if prefer_discrete { 0 } else { 1 },
                PhysicalDeviceType::VIRTUAL_GPU => 2,
                PhysicalDeviceType::OTHER => 3,
                _ => return None,
            };
            let extensions =
                unsafe { instance.enumerate_device_extension_properties(physical_device) }.ok()?;
            let supports_extension = |name| {
                extensions.iter().any(|extension| {
                    (unsafe { CStr::from_ptr(extension.extension_name.as_ptr()) }) == name
                })
            };
            if !supports_extension(KHR_SWAPCHAIN_NAME) {
                tracing::info!(
                    gpu = ?gpu_name,
                    "Skipping Vulkan GPU without swapchain support"
                );
                return None;
            }

            if let Some(DrmDevice(major, minor)) = compositor_device {
                if !supports_extension(ash::vk::EXT_PHYSICAL_DEVICE_DRM_NAME) {
                    tracing::info!(
                        gpu = ?gpu_name,
                        "Skipping Vulkan GPU without DRM device properties"
                    );
                    return None;
                }

                let mut drm = ash::vk::PhysicalDeviceDrmPropertiesEXT::default();
                let mut properties = ash::vk::PhysicalDeviceProperties2::default().push_next(&mut drm);
                unsafe { instance.get_physical_device_properties2(physical_device, &mut properties) };

                let device = (i64::from(major), i64::from(minor));
                // Wayland may identify the same GPU by its primary (display/rendering) or render-only DRM node.
                let matches_primary = drm.has_primary != 0
                    && (drm.primary_major, drm.primary_minor) == device;
                let matches_render = drm.has_render != 0
                    && (drm.render_major, drm.render_minor) == device;
                if !matches_primary && !matches_render {
                    tracing::info!(
                        gpu = ?gpu_name,
                        "Skipping Vulkan GPU that does not match Wayland's preferred device"
                    );
                    return None;
                }
            }

            let queue_family_index = unsafe {
                instance
                    .get_physical_device_queue_family_properties(physical_device)
                    .iter()
                    .enumerate()
                    .find_map(|(index, props)| {
                        let supports_graphics = props.queue_flags.contains(QueueFlags::GRAPHICS);
                        let supports_surface = surface_fns
                            .get_physical_device_surface_support(
                                physical_device,
                                index as u32,
                                surface,
                            )
                            .unwrap_or(false);
                        (supports_graphics && supports_surface).then_some(index as u32)
                    })
            };
            let Some(queue_family_index) = queue_family_index else {
                tracing::info!(
                    gpu = ?gpu_name,
                    "Skipping Vulkan GPU without graphics presentation support"
                );
                return None;
            };

            Some((rank, physical_device, queue_family_index, properties))
        })
        .min_by_key(|(rank, ..)| *rank)
        .map(|(_, physical_device, queue_family_index, properties)| {
            let gpu_name = properties
                .device_name_as_c_str()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            tracing::info!(
                gpu = %gpu_name,
                device_type = ?properties.device_type,
                "Selected Vulkan GPU"
            );
            (physical_device, queue_family_index, gpu_name)
        })
        .ok_or_else(|| "No suitable Vulkan physical device found, GPU-less software implementations are skipped".into())
}

fn create_logical_device(
    instance: &Instance,
    physical_device: PhysicalDevice,
    queue_family_index: u32,
) -> Result<(Device, Queue), Box<dyn std::error::Error>> {
    let queue_priorities = [1.0f32];
    let queue_create_info = DeviceQueueCreateInfo::default()
        .queue_family_index(queue_family_index)
        .queue_priorities(&queue_priorities);

    let features = PhysicalDeviceFeatures::default().sample_rate_shading(!cfg!(target_os = "android"));

    let extensions = DEVICE_EXTENSIONS
        .iter()
        .map(|extension| extension.as_ptr())
        .collect::<Vec<_>>();

    let create_info = DeviceCreateInfo::default()
        .queue_create_infos(std::slice::from_ref(&queue_create_info))
        .enabled_extension_names(&extensions)
        .enabled_features(&features);

    let device = unsafe { instance.create_device(physical_device, &create_info, None)? };

    let queue = unsafe { device.get_device_queue(queue_family_index, 0) };

    Ok((device, queue))
}

fn swapchain_image_extent(
    size: PhysicalSize<u32>,
    caps: &SurfaceCapabilitiesKHR,
    android: bool,
) -> Extent2D {
    // Android's WSI current extent can still describe the last queued buffer's
    // window size. Use the live native window size, within the advertised limits.
    if android || caps.current_extent.width == u32::MAX {
        Extent2D {
            width: size
                .width
                .max(caps.min_image_extent.width)
                .min(caps.max_image_extent.width),
            height: size
                .height
                .max(caps.min_image_extent.height)
                .min(caps.max_image_extent.height),
        }
    } else {
        caps.current_extent
    }
}

#[allow(clippy::type_complexity)]
fn create_swapchain(
    shared: &VulkanInner,
    surface: SurfaceKHR,
    size: PhysicalSize<u32>,
    old_swapchain: SwapchainKHR,
    transparent: bool,
    wayland: bool,
) -> Result<Option<(SwapchainKHR, Vec<Image>, Extent2D, Format)>, Box<dyn std::error::Error>> {
    if cfg!(target_os = "android") && (size.width == 0 || size.height == 0) {
        return Ok(None);
    }
    let surface_caps = unsafe {
        shared
            .surface_fns
            .get_physical_device_surface_capabilities(shared.physical_device, surface)?
    };

    let surface_formats = unsafe {
        shared
            .surface_fns
            .get_physical_device_surface_formats(shared.physical_device, surface)?
    };

    let formats = if cfg!(target_os = "android") {
        [Format::R8G8B8A8_UNORM, Format::B8G8R8A8_UNORM]
    } else {
        [Format::B8G8R8A8_UNORM, Format::R8G8B8A8_UNORM]
    };
    let format = formats
        .into_iter()
        .find_map(|preferred| {
            surface_formats.iter().find(|format| {
                format.format == preferred && format.color_space == ColorSpaceKHR::SRGB_NONLINEAR
            })
        })
        .ok_or("No suitable Vulkan surface format found")?;

    // Android's FIFO matches EGL's vsync pacing without MAILBOX's extra images.
    let present_mode = if wayland
        // SAFETY: this physical device and surface belong to `shared`'s live instance.
        && unsafe {
            shared
                .surface_fns
                .get_physical_device_surface_present_modes(shared.physical_device, surface)?
        }
        .contains(&PresentModeKHR::MAILBOX)
    {
        PresentModeKHR::MAILBOX
    } else {
        PresentModeKHR::FIFO
    };

    let extent = swapchain_image_extent(size, &surface_caps, cfg!(target_os = "android"));
    if extent.width == 0 || extent.height == 0 {
        return Ok(None);
    }

    // Ask Android for exactly the buffering WSI needs; keep the desktop image counts.
    let wanted_image_count = if cfg!(target_os = "android") {
        surface_caps.min_image_count
    } else if present_mode == PresentModeKHR::MAILBOX {
        3
    } else {
        2
    };
    let mut image_count = surface_caps.min_image_count.max(wanted_image_count);
    if surface_caps.max_image_count > 0 {
        image_count = image_count.min(surface_caps.max_image_count);
    }

    // Select a supported transparency mode.
    let composite_alpha = if transparent {
        if surface_caps
            .supported_composite_alpha
            .contains(CompositeAlphaFlagsKHR::PRE_MULTIPLIED)
        {
            CompositeAlphaFlagsKHR::PRE_MULTIPLIED
        } else if surface_caps
            .supported_composite_alpha
            .contains(CompositeAlphaFlagsKHR::POST_MULTIPLIED)
        {
            CompositeAlphaFlagsKHR::POST_MULTIPLIED
        } else {
            return Err("Vulkan surface does not support transparent composite alpha".into());
        }
    } else {
        CompositeAlphaFlagsKHR::OPAQUE
    };

    let transform = if cfg!(target_os = "android")
        && surface_caps.supported_transforms.contains(SurfaceTransformFlagsKHR::IDENTITY)
    {
        SurfaceTransformFlagsKHR::IDENTITY
    } else {
        surface_caps.current_transform
    };
    let usage = ImageUsageFlags::COLOR_ATTACHMENT
        | ImageUsageFlags::SAMPLED
        | ImageUsageFlags::TRANSFER_SRC
        | ImageUsageFlags::TRANSFER_DST;
    if !surface_caps.supported_usage_flags.contains(usage) {
        return Err("Vulkan swapchain cannot be used for Skia rendering and readback".into());
    }

    let create_info = SwapchainCreateInfoKHR::default()
        .surface(surface)
        .min_image_count(image_count)
        .image_format(format.format)
        .image_color_space(format.color_space)
        .image_extent(extent)
        .image_array_layers(1)
        .image_usage(usage)
        .image_sharing_mode(SharingMode::EXCLUSIVE)
        .queue_family_indices(std::slice::from_ref(&shared.queue_family_index))
        .pre_transform(transform)
        .composite_alpha(composite_alpha)
        .present_mode(present_mode)
        .clipped(true)
        .old_swapchain(old_swapchain);

    let swapchain = unsafe { shared.swapchain_fns.create_swapchain(&create_info, None)? };
    // SAFETY: the swapchain is live, and no image from it has been submitted yet.
    let images = match unsafe { shared.swapchain_fns.get_swapchain_images(swapchain) } {
        Ok(images) => images,
        Err(error) => {
            // SAFETY: the failed swapchain was never used by the GPU.
            unsafe { shared.swapchain_fns.destroy_swapchain(swapchain, None) };
            return Err(error.into());
        }
    };

    Ok(Some((swapchain, images, extent, format.format)))
}

#[allow(clippy::too_many_arguments)]
fn create_gr_context(
    entry: &Entry,
    instance: &Instance,
    physical_device: PhysicalDevice,
    device: &Device,
    queue: Queue,
    queue_family_index: u32,
    gpu_resource_cache_limit: usize,
    instance_extensions: &[*const c_char],
    api_version: u32,
) -> Result<DirectContext, Box<dyn std::error::Error>> {
    let get_proc = unsafe {
        |gpo: vk::GetProcOf| {
            let get_device_proc_addr = instance.fp_v1_0().get_device_proc_addr;

            match gpo {
                vk::GetProcOf::Instance(instance, name) => {
                    let vk_instance = ash::vk::Instance::from_raw(instance as _);
                    entry.get_instance_proc_addr(vk_instance, name)
                }
                vk::GetProcOf::Device(device, name) => {
                    let vk_device = ash::vk::Device::from_raw(device as _);
                    get_device_proc_addr(vk_device, name)
                }
            }
            .map(|f| f as _)
            .unwrap_or(ptr::null())
        }
    };

    let instance_extensions = instance_extensions
        .iter()
        .filter_map(|name| unsafe { CStr::from_ptr(*name) }.to_str().ok())
        .collect::<Vec<_>>();
    let device_extensions = DEVICE_EXTENSIONS
        .iter()
        .filter_map(|extension| extension.to_str().ok())
        .collect::<Vec<_>>();

    let max_api_version = vk::Version::new(
        api_version_major(api_version) as usize,
        api_version_minor(api_version) as usize,
        api_version_patch(api_version) as usize,
    );

    let backend_context = unsafe {
        vk::BackendContext::new_builder(
            instance.handle().as_raw() as _,
            physical_device.as_raw() as _,
            device.handle().as_raw() as _,
            (queue.as_raw() as _, queue_family_index as usize),
            &get_proc,
            Some(max_api_version),
        )
        .with_extensions(&instance_extensions, &device_extensions)
        .build()
    };

    let context_options = ContextOptions::default();

    let mut gr_context = direct_contexts::make_vulkan(&backend_context, &context_options)
        .ok_or("Failed to create Vulkan Skia context")?;

    gr_context.set_resource_cache_limit(gpu_resource_cache_limit.min(VULKAN_RESOURCE_CACHE_BYTES));

    Ok(gr_context)
}

fn create_semaphores(device: &Device, count: usize) -> Result<Vec<Semaphore>, ash::vk::Result> {
    let mut semaphores = Vec::with_capacity(count);
    for _ in 0..count {
        // SAFETY: these new synchronization objects belong to this driver and are idle.
        match unsafe { device.create_semaphore(&SemaphoreCreateInfo::default(), None) } {
            Ok(semaphore) => semaphores.push(semaphore),
            Err(error) => {
                for semaphore in semaphores {
                    // SAFETY: partial allocations here have not been submitted to the device.
                    unsafe { device.destroy_semaphore(semaphore, None) };
                }
                return Err(error);
            }
        }
    }
    Ok(semaphores)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_swapchain_uses_the_window_size_when_wsi_still_reports_the_previous_frame() {
        let extent = |width, height| Extent2D { width, height };
        let portrait = extent(1116, 2480);
        let landscape = extent(2480, 1116);
        let caps = |current_extent| SurfaceCapabilitiesKHR {
            current_extent,
            min_image_extent: extent(1, 1),
            max_image_extent: extent(4096, 4096),
            ..Default::default()
        };
        for (window, previous) in [(landscape, portrait), (portrait, landscape)] {
            let size = PhysicalSize::new(window.width, window.height);
            assert_eq!(swapchain_image_extent(size, &caps(previous), true), window);
            assert_eq!(
                swapchain_image_extent(size, &caps(previous), false),
                previous
            );
        }
        assert_eq!(
            swapchain_image_extent(PhysicalSize::new(1240, 1116), &caps(landscape), true),
            extent(1240, 1116),
        );
        assert_eq!(
            swapchain_image_extent(PhysicalSize::new(4200, 1116), &caps(landscape), true),
            extent(4096, 1116),
        );
    }
}
