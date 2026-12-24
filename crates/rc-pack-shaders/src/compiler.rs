//! Calls to the game's shader compiler (`shaderc`, public C interface). All the unsafe code of this crate is here.
#![allow(unsafe_code)]

use std::cell::Cell;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;

use rc_assets::source::parse_id;

use crate::{Program, Sources, Stage};

type Handle = *mut c_void;
type Resolve = extern "C" fn(Handle, *const c_char, c_int, *const c_char, usize) -> *mut Included;
type Release = extern "C" fn(Handle, *mut Included);

macro_rules! functions {
    ($($name:ident: fn($($arg:ty),*) $(-> $out:ty)?;)+) => {
        /// The library. It stays loaded until the process ends: nothing says that it can be unloaded safely.
        pub(crate) struct Library { $($name: unsafe extern "C" fn($($arg),*) $(-> $out)?),+ }

        impl Library {
            /// `path`: the file of [`crate::library::extract`], already checked.
            pub(crate) fn load(path: &Path) -> Result<Library, String> {
                // SAFETY: the library is the game's own, its start-up code is what the game runs too. The types are
                // those of the public header, and the functions stay valid: the library is never unloaded.
                unsafe {
                    let library = std::mem::ManuallyDrop::new(libloading::Library::new(path).map_err(|e| e.to_string())?);
                    Ok(Library {
                        $($name: *library
                            .get(concat!("shaderc_", stringify!($name)).as_bytes())
                            .map_err(|e| e.to_string())?),+
                    })
                }
            }
        }
    };
}

functions! {
    compiler_initialize: fn() -> Handle;
    compiler_release: fn(Handle);
    compile_options_initialize: fn() -> Handle;
    compile_options_release: fn(Handle);
    compile_options_set_target_env: fn(Handle, c_int, u32);
    compile_options_set_auto_bind_uniforms: fn(Handle, bool);
    compile_options_set_preserve_bindings: fn(Handle, bool);
    compile_options_set_generate_debug_info: fn(Handle);
    compile_options_set_optimization_level: fn(Handle, c_int);
    compile_options_add_macro_definition: fn(Handle, *const c_char, usize, *const c_char, usize);
    compile_options_set_include_callbacks: fn(Handle, Resolve, Release, Handle);
    compile_into_spv: fn(Handle, *const c_char, usize, c_int, *const c_char, *const c_char, Handle) -> Handle;
    result_get_compilation_status: fn(Handle) -> c_int;
    result_get_error_message: fn(Handle) -> *const c_char;
    result_get_length: fn(Handle) -> usize;
    result_get_bytes: fn(Handle) -> *const u8;
    result_release: fn(Handle);
}

/// Constants the game adds to those of the pipeline when it draws with Vulkan, on every card it accepts; the last one
/// for the cards of Apple only.
const CONSTANTS: &[&str] = if cfg!(all(target_vendor = "apple", target_arch = "aarch64")) {
    &[DEPTH_FROM_ZERO, BASE_INSTANCE_INCLUDED, "RENDERPEARL_EXPLICIT_DEPTH_INVARIANCE"]
} else {
    &[DEPTH_FROM_ZERO, BASE_INSTANCE_INCLUDED]
};
const DEPTH_FROM_ZERO: &str = "RENDERPEARL_DEPTH_IS_ZERO_TO_ONE";
const BASE_INSTANCE_INCLUDED: &str = "RENDERPEARL_INSTANCE_INDEX_INCLUDES_BASE_INSTANCE";

const VULKAN: c_int = 0;

/// Version of Vulkan, level of optimization.
type Settings = (u32, c_int);
/// Those of the game.
const VERDICT: Settings = (1 << 22 | 2 << 12, 0);
/// For [`crate::rewrite`]. Optimizing for speed puts every function in its caller, so that no image is an argument any
/// more; SPIR-V 1.3 is the newest that naga reads in full.
const DRAWING: Settings = (1 << 22 | 1 << 12, 2);

/// Only for one thread at a time, like in the game.
pub(crate) struct Compiler<'a> {
    library: &'a Library,
    handle: Handle,
}

impl Library {
    /// `None`: no memory left.
    pub(crate) fn compiler(&self) -> Option<Compiler<'_>> {
        // SAFETY: no argument; every thread may call it.
        let handle = unsafe { (self.compiler_initialize)() };
        (!handle.is_null()).then_some(Compiler { library: self, handle })
    }
}

impl Drop for Compiler<'_> {
    fn drop(&mut self) {
        // SAFETY: made by `compiler_initialize`, released once.
        unsafe { (self.library.compiler_release)(self.handle) }
    }
}

impl Compiler<'_> {
    /// SPIR-V of a program, with the settings of the game; `Err`: message of the compiler.
    pub(crate) fn compile(
        &self,
        program: &Program,
        defines: &[(String, Option<String>)],
        sources: &Sources,
    ) -> Result<Vec<u8>, String> {
        let text = sources.programs.get(program).ok_or("no such file")?;
        self.run(program, text, defines, sources, VERDICT)
    }

    /// The program once more, optimized, to be drawn by us; `text`: its own, or a completed one.
    pub(crate) fn optimized(
        &self,
        program: &Program,
        text: &str,
        defines: &[(String, Option<String>)],
        sources: &Sources,
    ) -> Result<Vec<u8>, String> {
        self.run(program, text, defines, sources, DRAWING)
    }

    fn run(
        &self,
        program: &Program,
        text: &str,
        defines: &[(String, Option<String>)],
        sources: &Sources,
        (vulkan, optimization): Settings,
    ) -> Result<Vec<u8>, String> {
        let name = CString::new(program.id.as_str()).map_err(|e| e.to_string())?;
        let kind = match program.stage {
            Stage::Vertex => 0,
            Stage::Fragment => 1,
        };
        let includes = Includes { sources, left: Cell::new(MOST_INCLUDED) };
        let l = self.library;
        // SAFETY: the texts go with their lengths and, like `includes`, outlive the call that reads them; `options`
        // and `result` are released once, after their last use.
        unsafe {
            let options = (l.compile_options_initialize)();
            (l.compile_options_set_target_env)(options, VULKAN, vulkan);
            (l.compile_options_set_auto_bind_uniforms)(options, true);
            (l.compile_options_set_preserve_bindings)(options, false);
            // Also keeps the names, which the links go by, from the optimizer.
            (l.compile_options_set_generate_debug_info)(options);
            (l.compile_options_set_optimization_level)(options, optimization);
            let own = CONSTANTS.iter().map(|name| (*name, ""));
            let given = defines.iter().map(|(name, value)| (name.as_str(), value.as_deref().unwrap_or_default()));
            for (name, value) in own.chain(given) {
                let (n, v) = (name.as_ptr().cast(), value.as_ptr().cast());
                (l.compile_options_add_macro_definition)(options, n, name.len(), v, value.len());
            }
            let user = (&raw const includes).cast_mut().cast();
            (l.compile_options_set_include_callbacks)(options, resolve, release, user);
            let (text_start, main) = (text.as_ptr().cast(), c"main".as_ptr());
            let result = (l.compile_into_spv)(self.handle, text_start, text.len(), kind, name.as_ptr(), main, options);
            let spirv = if (l.result_get_compilation_status)(result) == 0 {
                let (bytes, len) = ((l.result_get_bytes)(result), (l.result_get_length)(result));
                Ok(std::slice::from_raw_parts(bytes, len).to_vec())
            } else {
                Err(CStr::from_ptr((l.result_get_error_message)(result)).to_string_lossy().into_owned())
            };
            (l.result_release)(result);
            (l.compile_options_release)(options);
            spirv
        }
    }
}

/// What the compiler may ask for during one call.
struct Includes<'a> {
    sources: &'a Sources,
    /// Bytes it may still receive.
    left: Cell<usize>,
}

/// A file that includes itself has no end: the game fills its memory. Here it is a refusal, far above what a real
/// shader asks for.
const MOST_INCLUDED: usize = 64 << 20;
const DEEPEST_INCLUDE: usize = 256;
/// Counted for each include on top of its text, for the empty ones.
const INCLUDE_COST: usize = 1024;

impl<'a> Includes<'a> {
    /// Identifier and text of a file; `Err`: what the compiler puts in its message.
    fn find(&self, asked: &CStr, depth: usize) -> Result<(&'a str, &'a str), &'static str> {
        let id = asked.to_str().ok().and_then(parse_id).ok_or("not an identifier")?;
        let (id, text) = self.sources.includes.get_key_value(&id).ok_or("not found")?;
        let left = self.left.get().checked_sub(text.len() + INCLUDE_COST).filter(|_| depth <= DEEPEST_INCLUDE);
        self.left.set(left.ok_or("too many includes")?);
        Ok((id, text))
    }
}

/// Answer to an include, as the library reads it: an empty name means that the content is an error message.
#[repr(C)]
struct Included {
    name: *const c_char,
    name_len: usize,
    content: *const c_char,
    content_len: usize,
    user: Handle,
}

extern "C" fn resolve(
    user: Handle,
    asked: *const c_char,
    _kind: c_int,
    _from: *const c_char,
    depth: usize,
) -> *mut Included {
    // SAFETY: `user` is the `Includes` of the running call, on this thread; the library ends its texts with a zero.
    let (includes, asked) = unsafe { (&*user.cast::<Includes<'_>>(), CStr::from_ptr(asked)) };
    let (name, content) = includes.find(asked, depth).unwrap_or_else(|why| ("", why));
    Box::into_raw(Box::new(Included {
        name: name.as_ptr().cast(),
        name_len: name.len(),
        content: content.as_ptr().cast(),
        content_len: content.len(),
        user: std::ptr::null_mut(),
    }))
}

extern "C" fn release(_user: Handle, answer: *mut Included) {
    // SAFETY: made by `resolve`, handed back once.
    drop(unsafe { Box::from_raw(answer) });
}
