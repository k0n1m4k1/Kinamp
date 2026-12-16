//! Vulkan (ash): un pipeline de pantalla completa que dibuja en una imagen fuera de pantalla;
//! después se copia a un búfer visible por la CPU (ventana acoplada de Kinamp) o se escala a
//! la imagen del swapchain (pantalla completa). Un solo fotograma en vuelo: la CPU espera a la
//! GPU al final de cada uno (≤ 1 fotograma de latencia, sin colas que vaciar al redimensionar).
//!
//! Cadena de render: escena (un pipeline por efecto, `shaders/fx/*.glsl`: UBO de audio, el
//! fotograma anterior de la escena y el mapa del título en un búfer de almacenamiento) → 1..n
//! pasadas de post-proceso ([`PostFx`]: FXAA o, sin él, copia) en ping-pong → salida. La
//! escena alterna entre dos imágenes (la de este fotograma lee la del anterior: estelas,
//! fuego…). Toda pasada de
//! post-proceso comparte interfaz: textura de entrada (binding 0), sampler lineal (binding 1)
//! y 16 B de push constants (1/tamaño, tiempo, parámetro); añadir una = su `.frag` y una
//! entrada en [`POST_FX`]. Dos render passes compatibles (mismo formato) que solo difieren en
//! el layout final: `SHADER_READ_ONLY` (la lee la pasada siguiente) o `TRANSFER_SRC` (última:
//! se copia al host o al swapchain).
//!
//! macOS: no hay Vulkan del sistema; se usa MoltenVK (Vulkan sobre Metal, Apache-2.0). Se busca
//! `libMoltenVK.dylib` junto a este ejecutable, en Homebrew o el cargador de Vulkan del SDK
//! ([`vulkan_libs`]); hay que activar `VK_KHR_portability_enumeration` en la instancia y
//! `VK_KHR_portability_subset` en el dispositivo, y la superficie de la pantalla completa es
//! un `CAMetalLayer` (`VK_EXT_metal_surface`). La ventana acoplada no necesita superficie: los
//! fotogramas viajan por la memoria compartida, igual que en Windows y Linux.

use std::ffi::{CStr, c_char};
use std::path::PathBuf;

use ash::{Device, Entry, Instance, khr, vk};

/// Formato de la imagen fuera de pantalla: sus bytes B,G,R,A leídos como u32 little-endian
/// son 0xAARRGGBB, el formato de píxel de Kinamp (copia directa, sin convertir).
const FMT: vk::Format = vk::Format::B8G8R8A8_UNORM;

/// Datos del UBO (std140: arrays de vec4 = floats contiguos): onda, espectro, picos y 6 vec4
/// (`info`, `band`, `tinfo`, `extra`, `cfg`, `tempo`; ver `shaders/fx/common.glsl`).
pub const UBO_FLOATS: usize = vis_avs_proto::WAVE_N + 2 * vis_avs_proto::SPEC_N + 28;
/// Offset del primer vec4 de datos tras onda, espectro y picos.
pub const UBO_INFO: usize = vis_avs_proto::WAVE_N + 2 * vis_avs_proto::SPEC_N;

/// Mapa del título (cobertura 1 B/px), como `TW`/`TH` de `common.glsl`.
pub const TITLE_W: usize = 2048;
pub const TITLE_H: usize = 256;
/// Mapa de la letra (1 B/px): filas < `LYRIC_SPLIT` = línea que se canta, el resto = la
/// siguiente. Lo lee la pasada final (`shaders/lyric.glsl`), no los efectos: así no entra en
/// la memoria de estelas ni en el desenfoque de movimiento.
pub const LYRIC_W: usize = 2048;
pub const LYRIC_H: usize = 160;
pub const LYRIC_SPLIT: usize = 100;

static VERT: &[u8] = include_bytes!("../shaders/fullscreen.vert.spv");
/// SPIR-V de cada efecto, en el orden de `vis_avs_proto::EFFECTS`.
static EFFECTS: [&[u8]; 28] = [
    include_bytes!("../shaders/fx/0_scope.spv"),
    include_bytes!("../shaders/fx/1_trails.spv"),
    include_bytes!("../shaders/fx/2_radial.spv"),
    include_bytes!("../shaders/fx/3_tunnel.spv"),
    include_bytes!("../shaders/fx/4_stars.spv"),
    include_bytes!("../shaders/fx/5_plasma.spv"),
    include_bytes!("../shaders/fx/6_kaleido.spv"),
    include_bytes!("../shaders/fx/7_fire.spv"),
    include_bytes!("../shaders/fx/8_neon.spv"),
    include_bytes!("../shaders/fx/9_water.spv"),
    include_bytes!("../shaders/fx/10_spiral.spv"),
    include_bytes!("../shaders/fx/11_landscape.spv"),
    include_bytes!("../shaders/fx/12_superscope.spv"),
    include_bytes!("../shaders/fx/13_marble.spv"),
    include_bytes!("../shaders/fx/14_tower.spv"),
    include_bytes!("../shaders/fx/15_garden.spv"),
    include_bytes!("../shaders/fx/16_seabed.spv"),
    include_bytes!("../shaders/fx/17_road.spv"),
    include_bytes!("../shaders/fx/18_remolino.spv"),
    include_bytes!("../shaders/fx/19_espejo.spv"),
    include_bytes!("../shaders/fx/20_nebulosa.spv"),
    include_bytes!("../shaders/fx/21_hipertunel.spv"),
    include_bytes!("../shaders/fx/22_tinta.spv"),
    include_bytes!("../shaders/fx/23_explosion.spv"),
    include_bytes!("../shaders/fx/24_julia.spv"),
    include_bytes!("../shaders/fx/25_electrica.spv"),
    include_bytes!("../shaders/fx/26_mosaico.spv"),
    include_bytes!("../shaders/fx/27_aurora.spv"),
];
const _: () = assert!(EFFECTS.len() == vis_avs_proto::EFFECTS.len());

/// Pasadas de post-proceso disponibles (orden de aplicación = orden en la lista activa).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostFx {
    /// Antialiasing FXAA (embellecimiento: apagado por defecto).
    Fxaa = 0,
    /// Copia con alfa opaco: la pasada final cuando no hay otra.
    Copy = 1,
}

/// SPIR-V de cada [`PostFx`] (índice = discriminante).
static POST_FX: [&[u8]; 2] = [include_bytes!("../shaders/fxaa.frag.spv"), include_bytes!("../shaders/copy.frag.spv")];

/// Imágenes de la cadena: 2 de escena (actual y anterior) + 2 de ping-pong del post-proceso.
const CHAIN_MAX: usize = 4;

pub type VkResult<T> = Result<T, String>;

fn vkerr(what: &str) -> impl Fn(vk::Result) -> String + '_ {
    move |e| format!("{what}: {e:?}")
}

struct Buf {
    buf: vk::Buffer,
    mem: vk::DeviceMemory,
    ptr: *mut u8,
    size: u64,
    coherent: bool,
}

struct Img {
    image: vk::Image,
    mem: vk::DeviceMemory,
    view: vk::ImageView,
    fb: vk::Framebuffer,
}

/// Imágenes fuera de pantalla: `imgs[0..2]` = escena (alternas); `imgs[2..4]` = ping-pong del
/// post-proceso.
struct Target {
    w: u32,
    h: u32,
    imgs: Vec<Img>,
}

/// Superficie + swapchain de la ventana de pantalla completa.
pub struct Swap {
    /// La capa Metal de la ventana: debe vivir tanto como la superficie.
    #[cfg(target_os = "macos")]
    _layer: raw_window_metal::Layer,
    surface: vk::SurfaceKHR,
    chain: vk::SwapchainKHR,
    images: Vec<vk::Image>,
    pub extent: vk::Extent2D,
    acquire: vk::Semaphore,
    done: vk::Semaphore,
}

pub struct Gpu {
    _entry: Entry,
    instance: Instance,
    pdev: vk::PhysicalDevice,
    device: Device,
    queue: vk::Queue,
    qfam: u32,
    mem_props: vk::PhysicalDeviceMemoryProperties,
    surf: Option<khr::surface::Instance>,
    #[cfg(windows)]
    win32: Option<khr::win32_surface::Instance>,
    #[cfg(all(unix, not(target_os = "macos")))]
    xlib: Option<khr::xlib_surface::Instance>,
    #[cfg(target_os = "macos")]
    metal: Option<ash::ext::metal_surface::Instance>,
    swap_ext: Option<khr::swapchain::Device>,
    render_pass: vk::RenderPass,
    /// Igual que `render_pass` pero deja la imagen lista para muestrearla (post-proceso).
    rp_tex: vk::RenderPass,
    post_set_layout: vk::DescriptorSetLayout,
    post_layout: vk::PipelineLayout,
    post_pipes: Vec<vk::Pipeline>,
    sampler: vk::Sampler,
    /// Un set por imagen de la cadena (la entrada de la pasada que la lee).
    post_sets: Vec<vk::DescriptorSet>,
    /// Pasadas activas, en orden.
    post: Vec<PostFx>,
    set_layout: vk::DescriptorSetLayout,
    pipe_layout: vk::PipelineLayout,
    /// Un pipeline por efecto.
    pipelines: Vec<vk::Pipeline>,
    desc_pool: vk::DescriptorPool,
    /// `sets[i]`: escena que lee como fotograma anterior la imagen `i`.
    sets: Vec<vk::DescriptorSet>,
    ubo: Buf,
    title: Buf,
    lyric: Buf,
    /// Letra en la pasada final: (opacidad 0–1, ancho usado en px del mapa, 0, 0).
    pub lyric_pc: [f32; 4],
    /// Imagen de escena (0/1) del próximo fotograma.
    flip: usize,
    cmd_pool: vk::CommandPool,
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    target: Option<Target>,
    readback: Option<Buf>,
    pub name: String,
    /// Arranque, en ms: biblioteca + instancia + dispositivo, y pipelines (en macOS, MoltenVK
    /// traduce y compila ahí cada shader). Para `KINAMP_TIMING` y `--probe`.
    pub init_ms: (f64, f64),
}

fn has_ext(list: &[vk::ExtensionProperties], name: &CStr) -> bool {
    list.iter().any(|e| e.extension_name_as_c_str().is_ok_and(|n| n == name))
}

/// Biblioteca de Vulkan elegida a mano (cualquier sistema): ruta de `vulkan-1.dll`,
/// `libvulkan.so.1`, `libMoltenVK.dylib`…
pub const VULKAN_LIB_ENV: &str = "KINAMP_VULKAN_LIB";

/// Bibliotecas de Vulkan a probar en macOS, por orden: MoltenVK junto al ejecutable (la que
/// va en el zip), la de Homebrew (Apple Silicon e Intel) y, al final, el cargador de Vulkan
/// (SDK de LunarG o Homebrew), que necesita además un ICD instalado. Los nombres sin carpeta
/// los resuelve `dlopen` (`DYLD_LIBRARY_PATH`, `/usr/local/lib`, `/usr/lib`).
fn vulkan_libs(exe_dir: Option<PathBuf>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if let Some(d) = exe_dir {
        v.push(d.join("libMoltenVK.dylib"));
        if let Some(up) = d.parent() {
            v.push(up.join("libMoltenVK.dylib"));
        }
    }
    v.extend(
        ["/opt/homebrew/lib/libMoltenVK.dylib", "/usr/local/lib/libMoltenVK.dylib", "libMoltenVK.dylib", "libvulkan.1.dylib", "libvulkan.dylib", "/opt/homebrew/lib/libvulkan.1.dylib", "/usr/local/lib/libvulkan.1.dylib"]
            .into_iter()
            .map(PathBuf::from),
    );
    v
}

/// Carga la biblioteca de Vulkan. Windows y Linux: la del sistema. macOS: [`vulkan_libs`].
fn load_entry() -> VkResult<Entry> {
    if let Some(p) = std::env::var_os(VULKAN_LIB_ENV).filter(|p| !p.is_empty()) {
        // SAFETY: cargar una biblioteca ejecuta su código de inicio; la ruta la da el usuario.
        return unsafe { Entry::load_from(&p) }.map_err(|e| format!("no se pudo cargar {} ({VULKAN_LIB_ENV}): {e}", PathBuf::from(&p).display()));
    }
    if !cfg!(target_os = "macos") {
        // SAFETY: como arriba, con la biblioteca de Vulkan del sistema.
        return unsafe { Entry::load() }.map_err(|e| format!("no se pudo cargar la biblioteca de Vulkan ({e})"));
    }
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf()));
    let libs = vulkan_libs(exe_dir);
    // Las que llevan carpeta, solo si existen (errores de dlopen más claros y menos intentos).
    for lib in libs.iter().filter(|l| l.parent().is_none_or(|d| d.as_os_str().is_empty()) || l.is_file()) {
        // SAFETY: como arriba; rutas fijas del sistema o la carpeta del propio ejecutable.
        match unsafe { Entry::load_from(lib) } {
            Ok(e) => return Ok(e),
            Err(e) => {
                if std::env::var_os("KINAMP_TIMING").is_some() {
                    eprintln!("vis_avs-render: {}: {e}", lib.display());
                }
            }
        }
    }
    Err(format!("no se encuentra MoltenVK (libMoltenVK.dylib junto a vis_avs-render o instalada con «brew install molten-vk»); también vale {VULKAN_LIB_ENV}=<ruta>"))
}

impl Gpu {
    /// Carga Vulkan y crea dispositivo y pipeline. `Err` = no disponible (mensaje para el usuario).
    pub fn new() -> VkResult<Gpu> {
        let t0 = std::time::Instant::now();
        let entry = load_entry()?;
        let avail = unsafe { entry.enumerate_instance_extension_properties(None) }.map_err(vkerr("extensiones de instancia"))?;
        let mut exts: Vec<*const c_char> = Vec::new();
        let surf_ok = has_ext(&avail, khr::surface::NAME);
        #[cfg(windows)]
        let plat = khr::win32_surface::NAME;
        #[cfg(all(unix, not(target_os = "macos")))]
        let plat = khr::xlib_surface::NAME;
        #[cfg(target_os = "macos")]
        let plat = ash::ext::metal_surface::NAME;
        let plat_ok = surf_ok && has_ext(&avail, plat);
        if plat_ok {
            exts.push(khr::surface::NAME.as_ptr());
            exts.push(plat.as_ptr());
        }
        // macOS: MoltenVK no cumple Vulkan al completo («portability»). Con el cargador de
        // Vulkan sus dispositivos solo se enumeran si se pide; cargada directamente, la
        // extensión puede no anunciarse y no hace falta.
        let mut flags = vk::InstanceCreateFlags::empty();
        let portable = cfg!(target_os = "macos");
        if portable && has_ext(&avail, khr::portability_enumeration::NAME) {
            exts.push(khr::portability_enumeration::NAME.as_ptr());
            flags |= vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR;
        }
        let app = vk::ApplicationInfo::default().application_name(c"Kinamp AVS").application_version(1).engine_name(c"vis_avs").api_version(vk::make_api_version(0, 1, 1, 0));
        let ici = vk::InstanceCreateInfo::default().application_info(&app).enabled_extension_names(&exts).flags(flags);
        let instance = unsafe { entry.create_instance(&ici, None) }.map_err(vkerr("vkCreateInstance"))?;
        // Desde aquí, si algo falla, se destruye la instancia antes de volver.
        let pick = (|| -> VkResult<(vk::PhysicalDevice, u32, String, bool, bool)> {
            let devs = unsafe { instance.enumerate_physical_devices() }.map_err(vkerr("dispositivos"))?;
            let mut best: Option<(i32, vk::PhysicalDevice, u32, String, bool, bool)> = None;
            for d in devs {
                let props = unsafe { instance.get_physical_device_properties(d) };
                let qf = unsafe { instance.get_physical_device_queue_family_properties(d) };
                let Some(q) = qf.iter().position(|f| f.queue_flags.contains(vk::QueueFlags::GRAPHICS)) else { continue };
                let dexts = unsafe { instance.enumerate_device_extension_properties(d) }.unwrap_or_default();
                let score = match props.device_type {
                    vk::PhysicalDeviceType::DISCRETE_GPU => 3,
                    vk::PhysicalDeviceType::INTEGRATED_GPU => 2,
                    vk::PhysicalDeviceType::VIRTUAL_GPU => 1,
                    _ => 0,
                };
                let name = props.device_name_as_c_str().map(|c| c.to_string_lossy().into_owned()).unwrap_or_default();
                if best.as_ref().is_none_or(|b| score > b.0) {
                    best = Some((score, d, q as u32, name, has_ext(&dexts, khr::swapchain::NAME), has_ext(&dexts, khr::portability_subset::NAME)));
                }
            }
            best.map(|b| (b.1, b.2, b.3, b.4, b.5)).ok_or_else(|| "ningún dispositivo Vulkan con cola gráfica".to_string())
        })();
        let (pdev, qfam, name, swap_ok, subset) = match pick {
            Ok(x) => x,
            Err(e) => {
                unsafe { instance.destroy_instance(None) };
                return Err(e);
            }
        };
        let prio = [1.0f32];
        let qci = vk::DeviceQueueCreateInfo::default().queue_family_index(qfam).queue_priorities(&prio);
        let mut dexts: Vec<*const c_char> = if swap_ok && plat_ok { vec![khr::swapchain::NAME.as_ptr()] } else { Vec::new() };
        // La especificación obliga a activarla si el dispositivo la anuncia (MoltenVK).
        if portable && subset {
            dexts.push(khr::portability_subset::NAME.as_ptr());
        }
        let dci = vk::DeviceCreateInfo::default().queue_create_infos(std::slice::from_ref(&qci)).enabled_extension_names(&dexts);
        let device = match unsafe { instance.create_device(pdev, &dci, None) } {
            Ok(d) => d,
            Err(e) => {
                unsafe { instance.destroy_instance(None) };
                return Err(format!("vkCreateDevice ({name}): {e:?}"));
            }
        };
        let queue = unsafe { device.get_device_queue(qfam, 0) };
        let mem_props = unsafe { instance.get_physical_device_memory_properties(pdev) };
        let fs = plat_ok && swap_ok;
        let surf = fs.then(|| khr::surface::Instance::new(&entry, &instance));
        #[cfg(windows)]
        let win32 = fs.then(|| khr::win32_surface::Instance::new(&entry, &instance));
        #[cfg(all(unix, not(target_os = "macos")))]
        let xlib = fs.then(|| khr::xlib_surface::Instance::new(&entry, &instance));
        #[cfg(target_os = "macos")]
        let metal = fs.then(|| ash::ext::metal_surface::Instance::new(&entry, &instance));
        let swap_ext = fs.then(|| khr::swapchain::Device::new(&instance, &device));
        let mut g = Gpu {
            _entry: entry,
            instance,
            pdev,
            device,
            queue,
            qfam,
            mem_props,
            surf,
            #[cfg(windows)]
            win32,
            #[cfg(all(unix, not(target_os = "macos")))]
            xlib,
            #[cfg(target_os = "macos")]
            metal,
            swap_ext,
            render_pass: vk::RenderPass::null(),
            rp_tex: vk::RenderPass::null(),
            post_set_layout: vk::DescriptorSetLayout::null(),
            post_layout: vk::PipelineLayout::null(),
            post_pipes: Vec::new(),
            sampler: vk::Sampler::null(),
            post_sets: Vec::new(),
            post: Vec::new(),
            set_layout: vk::DescriptorSetLayout::null(),
            pipe_layout: vk::PipelineLayout::null(),
            pipelines: Vec::new(),
            desc_pool: vk::DescriptorPool::null(),
            sets: Vec::new(),
            ubo: Buf { buf: vk::Buffer::null(), mem: vk::DeviceMemory::null(), ptr: std::ptr::null_mut(), size: 0, coherent: true },
            title: Buf { buf: vk::Buffer::null(), mem: vk::DeviceMemory::null(), ptr: std::ptr::null_mut(), size: 0, coherent: true },
            lyric: Buf { buf: vk::Buffer::null(), mem: vk::DeviceMemory::null(), ptr: std::ptr::null_mut(), size: 0, coherent: true },
            lyric_pc: [0.0; 4],
            flip: 0,
            cmd_pool: vk::CommandPool::null(),
            cmd: vk::CommandBuffer::null(),
            fence: vk::Fence::null(),
            target: None,
            readback: None,
            name,
            init_ms: (0.0, 0.0),
        };
        let dev = t0.elapsed();
        g.build()?; // Drop libera lo creado si falla a medias.
        g.init_ms = (dev.as_secs_f64() * 1e3, (t0.elapsed() - dev).as_secs_f64() * 1e3);
        Ok(g)
    }

    pub fn fullscreen_supported(&self) -> bool {
        self.swap_ext.is_some()
    }

    fn mem_type(&self, bits: u32, want: vk::MemoryPropertyFlags) -> Option<u32> {
        (0..self.mem_props.memory_type_count).find(|&i| bits & (1 << i) != 0 && self.mem_props.memory_types[i as usize].property_flags.contains(want))
    }

    /// Búfer mapeado; con `cached` intenta memoria HOST_CACHED (lecturas de CPU rápidas).
    fn host_buf(&self, size: u64, usage: vk::BufferUsageFlags, cached: bool) -> VkResult<Buf> {
        let d = &self.device;
        unsafe {
            let buf = d.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage).sharing_mode(vk::SharingMode::EXCLUSIVE), None).map_err(vkerr("búfer"))?;
            let req = d.get_buffer_memory_requirements(buf);
            let vis = vk::MemoryPropertyFlags::HOST_VISIBLE;
            let coh = vk::MemoryPropertyFlags::HOST_COHERENT;
            let cac = vk::MemoryPropertyFlags::HOST_CACHED;
            let ty = (if cached { self.mem_type(req.memory_type_bits, vis | cac | coh).or_else(|| self.mem_type(req.memory_type_bits, vis | cac)) } else { None })
                .or_else(|| self.mem_type(req.memory_type_bits, vis | coh));
            let Some(ty) = ty else {
                d.destroy_buffer(buf, None);
                return Err("sin memoria visible por la CPU".into());
            };
            let coherent = self.mem_props.memory_types[ty as usize].property_flags.contains(coh);
            let mem = match d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None) {
                Ok(m) => m,
                Err(e) => {
                    d.destroy_buffer(buf, None);
                    return Err(format!("memoria del búfer: {e:?}"));
                }
            };
            let ptr = d.bind_buffer_memory(buf, mem, 0).and_then(|_| d.map_memory(mem, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()));
            match ptr {
                Ok(p) => Ok(Buf { buf, mem, ptr: p as *mut u8, size, coherent }),
                Err(e) => {
                    d.destroy_buffer(buf, None);
                    d.free_memory(mem, None);
                    Err(format!("mapear búfer: {e:?}"))
                }
            }
        }
    }

    fn free_buf(&self, b: &Buf) {
        unsafe {
            self.device.destroy_buffer(b.buf, None);
            self.device.free_memory(b.mem, None);
        }
    }

    fn make_rp(&self, final_layout: vk::ImageLayout) -> VkResult<vk::RenderPass> {
        let att = [vk::AttachmentDescription::default()
            .format(FMT)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::STORE)
            .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
            .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .final_layout(final_layout)];
        let refs = [vk::AttachmentReference { attachment: 0, layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL }];
        let sub = [vk::SubpassDescription::default().pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS).color_attachments(&refs)];
        // Antes: la imagen pudo leerse (copia, blit o pasada anterior). Después: la lee la
        // copia/blit o la pasada siguiente.
        let reads = vk::PipelineStageFlags::TRANSFER | vk::PipelineStageFlags::FRAGMENT_SHADER;
        let read_acc = vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::SHADER_READ;
        let deps = [
            vk::SubpassDependency::default()
                .src_subpass(vk::SUBPASS_EXTERNAL)
                .dst_subpass(0)
                .src_stage_mask(reads | vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
                .dst_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
                .src_access_mask(read_acc)
                .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE),
            vk::SubpassDependency::default()
                .src_subpass(0)
                .dst_subpass(vk::SUBPASS_EXTERNAL)
                .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
                .dst_stage_mask(reads)
                .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .dst_access_mask(read_acc),
        ];
        unsafe { self.device.create_render_pass(&vk::RenderPassCreateInfo::default().attachments(&att).subpasses(&sub).dependencies(&deps), None) }.map_err(vkerr("render pass"))
    }

    /// Pipeline de pantalla completa (triángulo único) con el fragment shader `frag`.
    fn make_pipeline(&self, frag: &[u8], layout: vk::PipelineLayout) -> VkResult<vk::Pipeline> {
        let d = &self.device;
        unsafe {
            let vcode = ash::util::read_spv(&mut std::io::Cursor::new(VERT)).map_err(|e| format!("SPIR-V: {e}"))?;
            let fcode = ash::util::read_spv(&mut std::io::Cursor::new(frag)).map_err(|e| format!("SPIR-V: {e}"))?;
            let vm = d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&vcode), None).map_err(vkerr("shader"))?;
            let fm = match d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&fcode), None) {
                Ok(m) => m,
                Err(e) => {
                    d.destroy_shader_module(vm, None);
                    return Err(format!("shader: {e:?}"));
                }
            };
            let stages = [
                vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vm).name(c"main"),
                vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(fm).name(c"main"),
            ];
            let vi = vk::PipelineVertexInputStateCreateInfo::default();
            let ia = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
            let vp = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
            let rs = vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL).cull_mode(vk::CullModeFlags::NONE).front_face(vk::FrontFace::COUNTER_CLOCKWISE).line_width(1.0);
            let ms = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let cba = [vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA)];
            let cb = vk::PipelineColorBlendStateCreateInfo::default().attachments(&cba);
            let dyn_st = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
            let ds = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dyn_st);
            let ci = vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages)
                .vertex_input_state(&vi)
                .input_assembly_state(&ia)
                .viewport_state(&vp)
                .rasterization_state(&rs)
                .multisample_state(&ms)
                .color_blend_state(&cb)
                .dynamic_state(&ds)
                .layout(layout)
                .render_pass(self.render_pass)
                .subpass(0);
            let r = d.create_graphics_pipelines(vk::PipelineCache::null(), &[ci], None);
            d.destroy_shader_module(vm, None);
            d.destroy_shader_module(fm, None);
            Ok(r.map_err(|(_, e)| format!("pipeline: {e:?}"))?[0])
        }
    }

    fn build(&mut self) -> VkResult<()> {
        self.render_pass = self.make_rp(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)?;
        self.rp_tex = self.make_rp(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)?;
        let d = &self.device;
        unsafe {
            let fr = vk::ShaderStageFlags::FRAGMENT;
            let binding = [
                vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).descriptor_count(1).stage_flags(fr),
                vk::DescriptorSetLayoutBinding::default().binding(1).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).descriptor_count(1).stage_flags(fr),
                vk::DescriptorSetLayoutBinding::default().binding(2).descriptor_type(vk::DescriptorType::SAMPLER).descriptor_count(1).stage_flags(fr),
                vk::DescriptorSetLayoutBinding::default().binding(3).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1).stage_flags(fr),
            ];
            self.set_layout = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&binding), None).map_err(vkerr("descriptor set layout"))?;
            let layouts = [self.set_layout];
            self.pipe_layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts), None).map_err(vkerr("pipeline layout"))?;
            let pb = [
                vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT),
                vk::DescriptorSetLayoutBinding::default().binding(1).descriptor_type(vk::DescriptorType::SAMPLER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT),
                vk::DescriptorSetLayoutBinding::default().binding(2).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT),
            ];
            self.post_set_layout = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&pb), None).map_err(vkerr("descriptor set layout"))?;
            let pls = [self.post_set_layout];
            let pcr = [vk::PushConstantRange { stage_flags: vk::ShaderStageFlags::FRAGMENT, offset: 0, size: 32 }];
            self.post_layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&pls).push_constant_ranges(&pcr), None).map_err(vkerr("pipeline layout"))?;
            let si = vk::SamplerCreateInfo::default()
                .mag_filter(vk::Filter::LINEAR)
                .min_filter(vk::Filter::LINEAR)
                .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
                .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                .max_lod(0.0);
            self.sampler = d.create_sampler(&si, None).map_err(vkerr("sampler"))?;
        }
        for spv in EFFECTS {
            let p = self.make_pipeline(spv, self.pipe_layout)?;
            self.pipelines.push(p);
        }
        for spv in POST_FX {
            let p = self.make_pipeline(spv, self.post_layout)?;
            self.post_pipes.push(p);
        }
        let d = &self.device;
        unsafe {
            let n = CHAIN_MAX as u32 + 2;
            let sizes = [
                vk::DescriptorPoolSize { ty: vk::DescriptorType::UNIFORM_BUFFER, descriptor_count: 2 },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::STORAGE_BUFFER, descriptor_count: 2 + CHAIN_MAX as u32 },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLED_IMAGE, descriptor_count: n },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLER, descriptor_count: n },
            ];
            self.desc_pool = d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(n).pool_sizes(&sizes), None).map_err(vkerr("descriptor pool"))?;
            let layouts = [self.set_layout; 2];
            self.sets = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.desc_pool).set_layouts(&layouts)).map_err(vkerr("descriptor set"))?;
            let pls = [self.post_set_layout; CHAIN_MAX];
            self.post_sets = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.desc_pool).set_layouts(&pls)).map_err(vkerr("descriptor set"))?;
        }
        self.ubo = self.host_buf((UBO_FLOATS * 4) as u64, vk::BufferUsageFlags::UNIFORM_BUFFER, false)?;
        self.title = self.host_buf((TITLE_W * TITLE_H) as u64, vk::BufferUsageFlags::STORAGE_BUFFER, false)?;
        unsafe { std::ptr::write_bytes(self.title.ptr, 0, TITLE_W * TITLE_H) };
        self.lyric = self.host_buf((LYRIC_W * LYRIC_H) as u64, vk::BufferUsageFlags::STORAGE_BUFFER, false)?;
        unsafe { std::ptr::write_bytes(self.lyric.ptr, 0, LYRIC_W * LYRIC_H) };
        {
            let linfo = [vk::DescriptorBufferInfo { buffer: self.lyric.buf, offset: 0, range: vk::WHOLE_SIZE }];
            for &set in &self.post_sets {
                let w = [vk::WriteDescriptorSet::default().dst_set(set).dst_binding(2).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&linfo)];
                unsafe { self.device.update_descriptor_sets(&w, &[]) };
            }
        }
        let d = &self.device;
        unsafe {
            let info = [vk::DescriptorBufferInfo { buffer: self.ubo.buf, offset: 0, range: vk::WHOLE_SIZE }];
            let tinfo = [vk::DescriptorBufferInfo { buffer: self.title.buf, offset: 0, range: vk::WHOLE_SIZE }];
            let si = [vk::DescriptorImageInfo { sampler: self.sampler, image_view: vk::ImageView::null(), image_layout: vk::ImageLayout::UNDEFINED }];
            for &set in &self.sets {
                let w = [
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).buffer_info(&info),
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(2).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&si),
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(3).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&tinfo),
                ];
                d.update_descriptor_sets(&w, &[]);
            }
            self.cmd_pool = d
                .create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(self.qfam).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER), None)
                .map_err(vkerr("command pool"))?;
            self.cmd = d
                .allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(self.cmd_pool).level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(1))
                .map_err(vkerr("command buffer"))?[0];
            self.fence = d.create_fence(&vk::FenceCreateInfo::default(), None).map_err(vkerr("fence"))?;
        }
        Ok(())
    }

    fn range() -> vk::ImageSubresourceRange {
        vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 }
    }

    fn layers() -> vk::ImageSubresourceLayers {
        vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 }
    }

    fn free_target(&mut self) {
        if let Some(t) = self.target.take() {
            for i in t.imgs {
                unsafe {
                    self.device.destroy_framebuffer(i.fb, None);
                    self.device.destroy_image_view(i.view, None);
                    self.device.destroy_image(i.image, None);
                    self.device.free_memory(i.mem, None);
                }
            }
        }
    }

    /// Activa las pasadas de post-proceso `fx`, en ese orden (vacío = solo la copia final).
    pub fn set_post(&mut self, fx: &[PostFx]) {
        self.post = if fx.is_empty() { vec![PostFx::Copy] } else { fx.to_vec() };
    }

    /// Copia el mapa del título (`TITLE_W`×`TITLE_H`, 1 B/px). Entre fotogramas: la GPU no lo
    /// está leyendo (se espera a cada fotograma).
    /// Copia el mapa de la letra (`LYRIC_W`×`LYRIC_H`, 1 B/px), como [`Self::set_title`].
    pub fn set_lyric(&mut self, px: &[u8]) {
        let n = px.len().min(LYRIC_W * LYRIC_H);
        unsafe { std::ptr::copy_nonoverlapping(px.as_ptr(), self.lyric.ptr, n) };
        if !self.lyric.coherent {
            let r = vk::MappedMemoryRange::default().memory(self.lyric.mem).offset(0).size(vk::WHOLE_SIZE);
            let _ = unsafe { self.device.flush_mapped_memory_ranges(&[r]) };
        }
    }

    pub fn set_title(&mut self, px: &[u8]) {
        let n = px.len().min(TITLE_W * TITLE_H);
        unsafe { std::ptr::copy_nonoverlapping(px.as_ptr(), self.title.ptr, n) };
        if !self.title.coherent {
            let r = vk::MappedMemoryRange::default().memory(self.title.mem).offset(0).size(vk::WHOLE_SIZE);
            let _ = unsafe { self.device.flush_mapped_memory_ranges(&[r]) };
        }
    }

    /// Olvida el fotograma anterior (al cambiar de efecto): las imágenes de escena a negro.
    pub fn reset_feedback(&mut self) {
        if let Some((w, h)) = self.target.as_ref().map(|t| (t.w, t.h)) {
            unsafe {
                let _ = self.device.device_wait_idle();
            }
            self.free_target();
            let _ = self.ensure_target(w, h);
        }
    }

    fn make_img(&self, w: u32, h: u32) -> VkResult<Img> {
        let d = &self.device;
        unsafe {
            let ici = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(FMT)
                .extent(vk::Extent3D { width: w, height: h, depth: 1 })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::SAMPLED)
                .sharing_mode(vk::SharingMode::EXCLUSIVE)
                .initial_layout(vk::ImageLayout::UNDEFINED);
            let image = d.create_image(&ici, None).map_err(vkerr("imagen"))?;
            let req = d.get_image_memory_requirements(image);
            let Some(ty) = self.mem_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL).or_else(|| self.mem_type(req.memory_type_bits, vk::MemoryPropertyFlags::empty())) else {
                d.destroy_image(image, None);
                return Err("sin memoria para la imagen".into());
            };
            let mem = match d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None) {
                Ok(m) => m,
                Err(e) => {
                    d.destroy_image(image, None);
                    return Err(format!("memoria de imagen: {e:?}"));
                }
            };
            if let Err(e) = d.bind_image_memory(image, mem, 0) {
                d.destroy_image(image, None);
                d.free_memory(mem, None);
                return Err(format!("bind imagen: {e:?}"));
            }
            let view = d
                .create_image_view(&vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(FMT).subresource_range(Self::range()), None)
                .map_err(vkerr("vista"))?;
            let views = [view];
            // Framebuffer creado con `render_pass`: compatible también con `rp_tex`.
            let fb = d
                .create_framebuffer(&vk::FramebufferCreateInfo::default().render_pass(self.render_pass).attachments(&views).width(w).height(h).layers(1), None)
                .map_err(vkerr("framebuffer"))?;
            Ok(Img { image, mem, view, fb })
        }
    }

    /// Cadena de imágenes de `w`×`h` (se recrea al cambiar el tamaño o el nº de pasadas).
    fn ensure_target(&mut self, w: u32, h: u32) -> VkResult<()> {
        let n = CHAIN_MAX;
        if self.target.as_ref().is_some_and(|t| (t.w, t.h, t.imgs.len()) == (w, h, n)) {
            return Ok(());
        }
        unsafe {
            let _ = self.device.device_wait_idle();
        }
        self.free_target();
        let mut imgs = Vec::with_capacity(n);
        for _ in 0..n {
            match self.make_img(w, h) {
                Ok(i) => imgs.push(i),
                Err(e) => {
                    self.target = Some(Target { w, h, imgs });
                    self.free_target();
                    return Err(e);
                }
            }
        }
        // Set de cada imagen como entrada de la pasada que la lee.
        for (i, img) in imgs.iter().enumerate() {
            let ii = [vk::DescriptorImageInfo { sampler: vk::Sampler::null(), image_view: img.view, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }];
            let si = [vk::DescriptorImageInfo { sampler: self.sampler, image_view: vk::ImageView::null(), image_layout: vk::ImageLayout::UNDEFINED }];
            let w = [
                vk::WriteDescriptorSet::default().dst_set(self.post_sets[i]).dst_binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&ii),
                vk::WriteDescriptorSet::default().dst_set(self.post_sets[i]).dst_binding(1).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&si),
            ];
            unsafe { self.device.update_descriptor_sets(&w, &[]) };
        }
        // Escena: set i lee la imagen i como fotograma anterior.
        for i in 0..2 {
            let ii = [vk::DescriptorImageInfo { sampler: vk::Sampler::null(), image_view: imgs[i].view, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }];
            let w = [vk::WriteDescriptorSet::default().dst_set(self.sets[i]).dst_binding(1).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&ii)];
            unsafe { self.device.update_descriptor_sets(&w, &[]) };
        }
        self.target = Some(Target { w, h, imgs });
        // Imágenes de escena a negro y en SHADER_READ_ONLY (la primera se lee sin escribirse).
        self.begin()?;
        let t = self.target.as_ref().unwrap();
        let clear = [vk::ClearValue { color: vk::ClearColorValue { float32: [0.0, 0.0, 0.0, 0.0] } }];
        let area = vk::Rect2D { offset: vk::Offset2D::default(), extent: vk::Extent2D { width: w, height: h } };
        for img in &t.imgs[..2] {
            let rp = vk::RenderPassBeginInfo::default().render_pass(self.rp_tex).framebuffer(img.fb).render_area(area).clear_values(&clear);
            unsafe {
                self.device.cmd_begin_render_pass(self.cmd, &rp, vk::SubpassContents::INLINE);
                self.device.cmd_end_render_pass(self.cmd);
            }
        }
        self.flip = 0;
        self.submit_wait(&[], &[])
    }

    /// Graba escena + post-proceso en `self.cmd` (abierto). Devuelve la imagen final, en
    /// `TRANSFER_SRC_OPTIMAL`.
    fn record_draw(&mut self, effect: usize, ubo: &[f32; UBO_FLOATS]) -> vk::Image {
        let cur = self.flip;
        self.flip ^= 1;
        let t = self.target.as_ref().unwrap();
        let d = &self.device;
        // Siempre hay al menos una pasada (la copia): la escena queda en SHADER_READ_ONLY para
        // leerla en el fotograma siguiente.
        let passes = self.post.len().max(1);
        let post: Vec<PostFx> = if self.post.is_empty() { vec![PostFx::Copy] } else { self.post.clone() };
        let pipeline = self.pipelines[effect.min(self.pipelines.len() - 1)];
        let clear = [vk::ClearValue { color: vk::ClearColorValue { float32: [0.0, 0.0, 0.0, 1.0] } }];
        let area = vk::Rect2D { offset: vk::Offset2D::default(), extent: vk::Extent2D { width: t.w, height: t.h } };
        let vp = [vk::Viewport { x: 0.0, y: 0.0, width: t.w as f32, height: t.h as f32, min_depth: 0.0, max_depth: 1.0 }];
        let rp_for = |last: bool| if last { self.render_pass } else { self.rp_tex };
        unsafe {
            std::ptr::copy_nonoverlapping(ubo.as_ptr() as *const u8, self.ubo.ptr, UBO_FLOATS * 4);
            let rp = vk::RenderPassBeginInfo::default().render_pass(self.rp_tex).framebuffer(t.imgs[cur].fb).render_area(area).clear_values(&clear);
            d.cmd_begin_render_pass(self.cmd, &rp, vk::SubpassContents::INLINE);
            d.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, pipeline);
            d.cmd_set_viewport(self.cmd, 0, &vp);
            d.cmd_set_scissor(self.cmd, 0, &[area]);
            d.cmd_bind_descriptor_sets(self.cmd, vk::PipelineBindPoint::GRAPHICS, self.pipe_layout, 0, &[self.sets[cur ^ 1]], &[]);
            d.cmd_draw(self.cmd, 3, 1, 0, 0);
            d.cmd_end_render_pass(self.cmd);
            // Post-proceso en ping-pong: escena → 2 → 3 → 2…
            let mut cur = cur;
            for (k, fx) in post.iter().enumerate().take(passes) {
                let dst = if cur == 2 { 3 } else { 2 };
                let last = k + 1 == passes;
                // La letra, solo en la última pasada (si no, se dibujaría dos veces).
                let lp = if last { self.lyric_pc } else { [0.0; 4] };
                let pc: [f32; 8] = [1.0 / t.w as f32, 1.0 / t.h as f32, ubo[UBO_INFO], 0.0, lp[0], lp[1], lp[2], lp[3]];
                let pc_bytes = std::slice::from_raw_parts(pc.as_ptr() as *const u8, 32);
                let rp = vk::RenderPassBeginInfo::default().render_pass(rp_for(last)).framebuffer(t.imgs[dst].fb).render_area(area).clear_values(&clear);
                d.cmd_begin_render_pass(self.cmd, &rp, vk::SubpassContents::INLINE);
                d.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, self.post_pipes[*fx as usize]);
                d.cmd_set_viewport(self.cmd, 0, &vp);
                d.cmd_set_scissor(self.cmd, 0, &[area]);
                d.cmd_bind_descriptor_sets(self.cmd, vk::PipelineBindPoint::GRAPHICS, self.post_layout, 0, &[self.post_sets[cur]], &[]);
                d.cmd_push_constants(self.cmd, self.post_layout, vk::ShaderStageFlags::FRAGMENT, 0, pc_bytes);
                d.cmd_draw(self.cmd, 3, 1, 0, 0);
                d.cmd_end_render_pass(self.cmd);
                cur = dst;
            }
            t.imgs[cur].image
        }
    }

    fn begin(&self) -> VkResult<()> {
        unsafe {
            self.device.reset_command_buffer(self.cmd, vk::CommandBufferResetFlags::empty()).map_err(vkerr("reset"))?;
            self.device.begin_command_buffer(self.cmd, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).map_err(vkerr("begin"))
        }
    }

    fn submit_wait(&self, wait: &[vk::Semaphore], signal: &[vk::Semaphore]) -> VkResult<()> {
        let d = &self.device;
        unsafe {
            d.end_command_buffer(self.cmd).map_err(vkerr("end"))?;
            let cmds = [self.cmd];
            let stages = [vk::PipelineStageFlags::TRANSFER];
            let mut si = vk::SubmitInfo::default().command_buffers(&cmds).signal_semaphores(signal);
            if !wait.is_empty() {
                si = si.wait_semaphores(wait).wait_dst_stage_mask(&stages);
            }
            d.queue_submit(self.queue, &[si], self.fence).map_err(vkerr("vkQueueSubmit"))?;
            // 2 s: más es un dispositivo perdido o colgado.
            d.wait_for_fences(&[self.fence], true, 2_000_000_000).map_err(vkerr("esperando a la GPU"))?;
            d.reset_fences(&[self.fence]).map_err(vkerr("reset fence"))
        }
    }

    /// Dibuja `w`×`h` y deja los píxeles 0xAARRGGBB en `out` (ventana acoplada).
    pub fn render_to_host(&mut self, w: u32, h: u32, effect: usize, ubo: &[f32; UBO_FLOATS], out: impl FnOnce(&[u32])) -> VkResult<()> {
        self.ensure_target(w, h)?;
        let need = w as u64 * h as u64 * 4;
        if self.readback.as_ref().is_none_or(|b| b.size < need) {
            if let Some(b) = self.readback.take() {
                self.free_buf(&b);
            }
            self.readback = Some(self.host_buf(need, vk::BufferUsageFlags::TRANSFER_DST, true)?);
        }
        self.begin()?;
        let out_img = self.record_draw(effect, ubo);
        let rb = self.readback.as_ref().unwrap();
        unsafe {
            let region = vk::BufferImageCopy {
                buffer_offset: 0,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image_subresource: Self::layers(),
                image_offset: vk::Offset3D::default(),
                image_extent: vk::Extent3D { width: w, height: h, depth: 1 },
            };
            self.device.cmd_copy_image_to_buffer(self.cmd, out_img, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, rb.buf, &[region]);
            let bar = vk::BufferMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .buffer(rb.buf)
                .offset(0)
                .size(vk::WHOLE_SIZE);
            self.device.cmd_pipeline_barrier(self.cmd, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::HOST, vk::DependencyFlags::empty(), &[], &[bar], &[]);
        }
        self.submit_wait(&[], &[])?;
        let rb = self.readback.as_ref().unwrap();
        unsafe {
            if !rb.coherent {
                let r = vk::MappedMemoryRange::default().memory(rb.mem).offset(0).size(vk::WHOLE_SIZE);
                self.device.invalidate_mapped_memory_ranges(&[r]).map_err(vkerr("invalidate"))?;
            }
            out(std::slice::from_raw_parts(rb.ptr as *const u32, (w * h) as usize));
        }
        Ok(())
    }

    // ------------------------------------------------------------ pantalla completa

    /// Crea superficie y swapchain para la ventana (Win32, Xlib o, en macOS, una capa Metal).
    pub fn create_swap(&mut self, window: &winit::window::Window) -> VkResult<Swap> {
        #[cfg(all(unix, not(target_os = "macos")))]
        use winit::raw_window_handle::RawDisplayHandle;
        use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawWindowHandle};
        let (Some(surf), Some(_)) = (&self.surf, &self.swap_ext) else { return Err("este dispositivo no admite presentar en ventana".into()) };
        let wh = window.window_handle().map_err(|e| e.to_string())?.as_raw();
        let dh = window.display_handle().map_err(|e| e.to_string())?.as_raw();
        // macOS: capa Metal bajo la vista de la ventana (subcapa que sigue su tamaño y escala).
        // SAFETY: `ns_view` viene de una ventana viva de winit y estamos en el hilo principal
        // (el del bucle de eventos), que es lo que exige `from_ns_view`.
        #[cfg(target_os = "macos")]
        let layer = match wh {
            RawWindowHandle::AppKit(h) => unsafe { raw_window_metal::Layer::from_ns_view(h.ns_view) },
            _ => return Err("tipo de ventana no soportado (se necesita AppKit)".into()),
        };
        let surface = unsafe {
            match (wh, dh) {
                #[cfg(windows)]
                (RawWindowHandle::Win32(h), _) => {
                    let ci = vk::Win32SurfaceCreateInfoKHR::default().hinstance(h.hinstance.map(|x| x.get()).unwrap_or(0)).hwnd(h.hwnd.get());
                    self.win32.as_ref().unwrap().create_win32_surface(&ci, None).map_err(vkerr("superficie Win32"))?
                }
                #[cfg(target_os = "macos")]
                (RawWindowHandle::AppKit(_), _) => {
                    let ci = vk::MetalSurfaceCreateInfoEXT::default().layer(layer.as_ptr().as_ptr());
                    self.metal.as_ref().unwrap().create_metal_surface(&ci, None).map_err(vkerr("superficie Metal"))?
                }
                #[cfg(all(unix, not(target_os = "macos")))]
                (RawWindowHandle::Xlib(w), RawDisplayHandle::Xlib(d)) => {
                    let dpy = d.display.map(|p| p.as_ptr()).ok_or("sin display X11")?;
                    let ci = vk::XlibSurfaceCreateInfoKHR::default().dpy(dpy as *mut vk::Display).window(w.window as vk::Window);
                    self.xlib.as_ref().unwrap().create_xlib_surface(&ci, None).map_err(vkerr("superficie Xlib"))?
                }
                _ => {
                    let _ = dh;
                    return Err("tipo de ventana no soportado (se necesita Win32, X11 o AppKit)".into());
                }
            }
        };
        let ok = unsafe { surf.get_physical_device_surface_support(self.pdev, self.qfam, surface) }.unwrap_or(false);
        if !ok {
            unsafe { surf.destroy_surface(surface, None) };
            return Err("la cola gráfica no puede presentar en esta ventana".into());
        }
        let size = window.inner_size();
        let d = &self.device;
        let sem = |d: &Device| unsafe { d.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) };
        let (acquire, done) = match (sem(d), sem(d)) {
            (Ok(a), Ok(b)) => (a, b),
            _ => {
                unsafe { surf.destroy_surface(surface, None) };
                return Err("semáforos".into());
            }
        };
        let mut s = Swap {
            #[cfg(target_os = "macos")]
            _layer: layer,
            surface,
            chain: vk::SwapchainKHR::null(),
            images: Vec::new(),
            extent: vk::Extent2D { width: size.width, height: size.height },
            acquire,
            done,
        };
        if let Err(e) = self.rebuild_swap(&mut s, size.width, size.height) {
            self.destroy_swap(s);
            return Err(e);
        }
        Ok(s)
    }

    /// (Re)crea el swapchain al tamaño de la ventana.
    pub fn rebuild_swap(&mut self, s: &mut Swap, w: u32, h: u32) -> VkResult<()> {
        let surf = self.surf.as_ref().unwrap();
        let sw = self.swap_ext.as_ref().unwrap();
        unsafe {
            let _ = self.device.device_wait_idle();
            let caps = surf.get_physical_device_surface_capabilities(self.pdev, s.surface).map_err(vkerr("capacidades de superficie"))?;
            let fmts = surf.get_physical_device_surface_formats(self.pdev, s.surface).map_err(vkerr("formatos de superficie"))?;
            let fmt = *fmts.iter().find(|f| f.format == vk::Format::B8G8R8A8_UNORM).or(fmts.first()).ok_or("superficie sin formatos")?;
            if !caps.supported_usage_flags.contains(vk::ImageUsageFlags::TRANSFER_DST) {
                return Err("el swapchain no admite copias (TRANSFER_DST)".into());
            }
            let extent = if caps.current_extent.width != u32::MAX {
                caps.current_extent
            } else {
                vk::Extent2D { width: w.clamp(caps.min_image_extent.width, caps.max_image_extent.width), height: h.clamp(caps.min_image_extent.height, caps.max_image_extent.height) }
            };
            if extent.width == 0 || extent.height == 0 {
                s.extent = extent;
                return Ok(()); // minimizada: sin swapchain hasta el próximo tamaño
            }
            let mut n = caps.min_image_count + 1;
            if caps.max_image_count > 0 {
                n = n.min(caps.max_image_count);
            }
            let alpha = [vk::CompositeAlphaFlagsKHR::OPAQUE, vk::CompositeAlphaFlagsKHR::INHERIT, vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED, vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED]
                .into_iter()
                .find(|a| caps.supported_composite_alpha.contains(*a))
                .unwrap_or(vk::CompositeAlphaFlagsKHR::OPAQUE);
            let old = s.chain;
            let ci = vk::SwapchainCreateInfoKHR::default()
                .surface(s.surface)
                .min_image_count(n)
                .image_format(fmt.format)
                .image_color_space(fmt.color_space)
                .image_extent(extent)
                .image_array_layers(1)
                .image_usage(vk::ImageUsageFlags::TRANSFER_DST)
                .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                .pre_transform(caps.current_transform)
                .composite_alpha(alpha)
                .present_mode(vk::PresentModeKHR::FIFO)
                .clipped(true)
                .old_swapchain(old);
            let chain = sw.create_swapchain(&ci, None).map_err(vkerr("swapchain"))?;
            if old != vk::SwapchainKHR::null() {
                sw.destroy_swapchain(old, None);
            }
            s.chain = chain;
            s.images = sw.get_swapchain_images(chain).map_err(vkerr("imágenes del swapchain"))?;
            s.extent = extent;
        }
        Ok(())
    }

    pub fn destroy_swap(&mut self, s: Swap) {
        unsafe {
            let _ = self.device.device_wait_idle();
            if let Some(sw) = &self.swap_ext
                && s.chain != vk::SwapchainKHR::null()
            {
                sw.destroy_swapchain(s.chain, None);
            }
            self.device.destroy_semaphore(s.acquire, None);
            self.device.destroy_semaphore(s.done, None);
            if let Some(surf) = &self.surf {
                surf.destroy_surface(s.surface, None);
            }
        }
    }

    /// Dibuja a tamaño del swapchain y lo presenta. `Ok(false)` = hay que recrear el swapchain.
    pub fn render_to_swap(&mut self, s: &Swap, effect: usize, ubo: &[f32; UBO_FLOATS]) -> VkResult<bool> {
        if s.chain == vk::SwapchainKHR::null() || s.extent.width == 0 || s.extent.height == 0 {
            return Ok(true);
        }
        let (w, h) = (s.extent.width, s.extent.height);
        self.ensure_target(w, h)?;
        let sw = self.swap_ext.as_ref().unwrap().clone();
        let idx = match unsafe { sw.acquire_next_image(s.chain, 1_000_000_000, s.acquire, vk::Fence::null()) } {
            Ok((i, _)) => i,
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => return Ok(false),
            Err(vk::Result::TIMEOUT) | Err(vk::Result::NOT_READY) => return Ok(true),
            Err(e) => return Err(format!("acquire: {e:?}")),
        };
        let img = s.images[idx as usize];
        self.begin()?;
        let out_img = self.record_draw(effect, ubo);
        unsafe {
            let to_dst = vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(img)
                .subresource_range(Self::range());
            self.device.cmd_pipeline_barrier(self.cmd, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &[], &[], &[to_dst]);
            let o = [vk::Offset3D::default(), vk::Offset3D { x: w as i32, y: h as i32, z: 1 }];
            let blit = vk::ImageBlit { src_subresource: Self::layers(), src_offsets: o, dst_subresource: Self::layers(), dst_offsets: o };
            self.device.cmd_blit_image(self.cmd, out_img, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, img, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &[blit], vk::Filter::NEAREST);
            let to_present = vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::empty())
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(img)
                .subresource_range(Self::range());
            self.device.cmd_pipeline_barrier(self.cmd, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::BOTTOM_OF_PIPE, vk::DependencyFlags::empty(), &[], &[], &[to_present]);
        }
        self.submit_wait(&[s.acquire], &[s.done])?;
        let waits = [s.done];
        let chains = [s.chain];
        let idxs = [idx];
        let pi = vk::PresentInfoKHR::default().wait_semaphores(&waits).swapchains(&chains).image_indices(&idxs);
        match unsafe { sw.queue_present(self.queue, &pi) } {
            Ok(false) => Ok(true),
            Ok(true) | Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => Ok(false),
            Err(e) => Err(format!("present: {e:?}")),
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
        }
        self.free_target();
        if let Some(b) = self.readback.take() {
            self.free_buf(&b);
        }
        let d = &self.device;
        unsafe {
            for b in [&self.ubo, &self.title, &self.lyric] {
                if b.buf != vk::Buffer::null() {
                    d.destroy_buffer(b.buf, None);
                    d.free_memory(b.mem, None);
                }
            }
            d.destroy_fence(self.fence, None);
            d.destroy_command_pool(self.cmd_pool, None);
            d.destroy_descriptor_pool(self.desc_pool, None);
            for p in self.pipelines.iter().chain(&self.post_pipes) {
                d.destroy_pipeline(*p, None);
            }
            d.destroy_sampler(self.sampler, None);
            d.destroy_pipeline_layout(self.post_layout, None);
            d.destroy_descriptor_set_layout(self.post_set_layout, None);
            d.destroy_render_pass(self.rp_tex, None);
            d.destroy_pipeline_layout(self.pipe_layout, None);
            d.destroy_descriptor_set_layout(self.set_layout, None);
            d.destroy_render_pass(self.render_pass, None);
            d.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}
