//! Unpacks `lib/` from `modloader.jar`, shares `Bridge`, and manages the Java `ModLoader` instance.

use std::collections::HashSet;
use std::ffi::CString;
use std::fs::{self, File};
use std::io::{Read, copy};
use std::path::{Component, Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, process};

use zip::ZipArchive;

use crate::abi::{JNI_OK, JVMTI_ERROR_NONE, JValue, jobject, jsize};
use crate::jni::Env;
use crate::jvmti::Jvmti;
use crate::natives::register_jvm_natives;
use crate::refs;

static UNPACK_COUNTER: AtomicU64 = AtomicU64::new(0);

/// @agent gemini-4-neon
pub(crate) unsafe fn close_loader(env: Env, loader: jobject) {
    if unsafe { env.push_local_frame(16) } != JNI_OK {
        return;
    }
    let cls = unsafe { env.get_object_class(loader) };
    if !cls.is_null() {
        let close = unsafe { env.get_method_id(cls, c"close", c"()V") };
        if !close.is_null() {
            unsafe { env.call_void_method(loader, close, &[]) };
        }
        let _ = unsafe { env.take_exception() };
    }
    unsafe { env.pop_local_frame(null_mut()) };
}

/// @agent gemini-4-neon
pub(crate) unsafe fn invoke_apply(env: Env, loader: jobject, request: &str) -> Result<String, String> {
    if unsafe { env.push_local_frame(16) } != JNI_OK {
        return Err("PushLocalFrame failed".to_string());
    }
    let result = unsafe { invoke_apply_inner(env, loader, request) };
    unsafe { env.pop_local_frame(null_mut()) };
    result
}

/// @agent gemini-4-neon
unsafe fn invoke_apply_inner(env: Env, loader: jobject, request: &str) -> Result<String, String> {
    let cls = unsafe { env.get_object_class(loader) };
    if cls.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "cannot read ModLoader class".to_string()));
    }
    let apply = unsafe { env.get_method_id(cls, c"apply", c"(Ljava/lang/Object;)Ljava/lang/Object;") };
    if apply.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "ModLoader.apply not found".to_string()));
    }
    let arg = unsafe { env.new_string_utf(request) };
    if arg.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "cannot allocate request string".to_string()));
    }
    let answer_obj = unsafe { env.call_object_method(loader, apply, &[JValue::obj(arg)]) };
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }
    unsafe { env.get_string(answer_obj) }.ok_or_else(|| "ModLoader.apply returned null".to_string())
}

/// Finds the game's class loader, unpacks lib/ from modloader.jar, loads Bridge once, and instantiates ModLoader.
///
/// @agent gemini-4-neon
pub(crate) unsafe fn start_loader(env: Env, jvmti: Jvmti, jar: &Path) -> Result<jobject, String> {
    if unsafe { env.push_local_frame(64) } != JNI_OK {
        return Err("PushLocalFrame failed".to_string());
    }
    let started = unsafe { start_loader_inner(env, jvmti, jar) };
    unsafe { env.pop_local_frame(null_mut()) };
    started
}

/// @agent gemini-4-neon
/// @agent deepseek-v4.1-flash
unsafe fn start_loader_inner(env: Env, jvmti: Jvmti, jar: &Path) -> Result<jobject, String> {
    let game_loader = unsafe { find_game_class_loader(env, jvmti) }?;
    let lib = unsafe { unpack_lib(env, jar) }?;
    let boot_jar = first_jar(&lib.join("boot"))?;

    let bridge = unsafe { env.find_class(c"net/ccbluex/modloader/bridge/Bridge") };
    if bridge.is_null() {
        unsafe { env.exception_clear() };
        let c_boot = path_to_cstring(&boot_jar)?;
        let err = unsafe { jvmti.add_to_bootstrap_class_loader_search(&c_boot) };
        if err != JVMTI_ERROR_NONE {
            return Err(format!(
                "AddToBootstrapClassLoaderSearch failed: {}",
                unsafe { jvmti.error_name(err) }
            ));
        }
    } else {
        unsafe { env.delete_local_ref(bridge) };
    }
    unsafe { share_bridge(env, game_loader, &boot_jar) }?;

    let runtime_jars = sorted_jars(&lib.join("runtime"))?;
    let url_cls = unsafe { env.find_class(c"java/net/URL") };
    if url_cls.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "java.net.URL not found".to_string()));
    }
    let urls = unsafe { env.new_object_array(runtime_jars.len() as jsize, url_cls, null_mut()) };
    if urls.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "cannot allocate URL[]".to_string()));
    }
    for (idx, runtime_jar) in runtime_jars.iter().enumerate() {
        let url = unsafe { path_to_java_url(env, runtime_jar) }?;
        unsafe { env.set_object_array_element(urls, idx as jsize, url) };
        unsafe { env.delete_local_ref(url) };
    }

    let ucl_cls = unsafe { env.find_class(c"java/net/URLClassLoader") };
    if ucl_cls.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "java.net.URLClassLoader not found".to_string()));
    }
    let ucl_ctor = unsafe {
        env.get_method_id(
            ucl_cls,
            c"<init>",
            c"(Ljava/lang/String;[Ljava/net/URL;Ljava/lang/ClassLoader;)V",
        )
    };
    let name = unsafe { env.new_string_utf("modloader") };
    let ucl = unsafe { env.new_object(ucl_cls, ucl_ctor, &[JValue::obj(name), JValue::obj(urls), JValue::obj(game_loader)]) };
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }

    let load_class = unsafe { env.get_method_id(ucl_cls, c"loadClass", c"(Ljava/lang/String;)Ljava/lang/Class;") };

    let jvm_name = unsafe { env.new_string_utf("net.ccbluex.modloader.Jvm") };
    let jvm_cls = unsafe { env.call_object_method(ucl, load_class, &[JValue::obj(jvm_name)]) };
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }
    unsafe { register_jvm_natives(env, jvm_cls) }?;

    let loader_name = unsafe { env.new_string_utf("net.ccbluex.modloader.ModLoader") };
    let loader_cls = unsafe { env.call_object_method(ucl, load_class, &[JValue::obj(loader_name)]) };
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }
    let loader_ctor = unsafe { env.get_method_id(loader_cls, c"<init>", c"(Ljava/nio/file/Path;)V") };
    if loader_ctor.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "ModLoader(Path) not found".to_string()));
    }
    let lib_path = unsafe { path_to_java_path(env, &lib) }?;
    let loader_obj = unsafe { env.new_object(loader_cls, loader_ctor, &[JValue::obj(lib_path)]) };
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }
    let global = unsafe { refs::orig_new_global_ref(env, loader_obj) };
    if global.is_null() {
        return Err("NewGlobalRef(ModLoader) returned null".to_string());
    }
    Ok(global)
}

/// Teaches the game's loader the bridge class when it does not delegate to the bootstrap loader.
///
/// @agent deepseek-v4.1-flash
/// @agent gemini-4-neon
unsafe fn share_bridge(env: Env, loader: jobject, boot_jar: &Path) -> Result<(), String> {
    if loader.is_null() {
        return Ok(());
    }
    if unsafe { env.push_local_frame(16) } != JNI_OK {
        return Err("PushLocalFrame failed".to_string());
    }
    let result = unsafe { share_bridge_inner(env, loader, boot_jar) };
    unsafe { env.pop_local_frame(null_mut()) };
    result
}

/// @agent deepseek-v4.1-flash
/// @agent gemini-4-neon
unsafe fn share_bridge_inner(env: Env, loader: jobject, boot_jar: &Path) -> Result<(), String> {
    let loader_cls = unsafe { env.get_object_class(loader) };
    let load_class = unsafe { env.get_method_id(loader_cls, c"loadClass", c"(Ljava/lang/String;)Ljava/lang/Class;") };
    if load_class.is_null() {
        return Err(unsafe { env.take_exception() }.unwrap_or_else(|| "ClassLoader.loadClass not found".to_string()));
    }
    let name = unsafe { env.new_string_utf("net.ccbluex.modloader.bridge.Bridge") };
    let found = unsafe { env.call_object_method(loader, load_class, &[JValue::obj(name)]) };
    if !found.is_null() {
        return Ok(());
    }
    unsafe { env.exception_clear() };

    let bytes = entry_bytes(boot_jar, "net/ccbluex/modloader/bridge/Bridge.class")?;
    let defined = unsafe { env.define_class(c"net/ccbluex/modloader/bridge/Bridge", loader, &bytes) };
    if defined.is_null() {
        return Err(unsafe { env.take_exception() }
            .unwrap_or_else(|| "DefineClass(Bridge) returned null".to_string()));
    }
    Ok(())
}

/// @agent deepseek-v4.1-flash
pub(crate) fn entry_bytes(jar: &Path, name: &str) -> Result<Vec<u8>, String> {
    let file = File::open(jar).map_err(|e| format!("cannot open {}: {e}", jar.display()))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("cannot read {}: {e}", jar.display()))?;
    let mut entry = archive
        .by_name(name)
        .map_err(|_| format!("{name} is missing from {}", jar.display()))?;
    let mut bytes = Vec::with_capacity(entry.size() as usize);
    entry
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read {name} from {}: {e}", jar.display()))?;
    Ok(bytes)
}

/// @agent gemini-4-neon
unsafe fn find_game_class_loader(env: Env, jvmti: Jvmti) -> Result<jobject, String> {
    if unsafe { env.push_local_frame(64) } != JNI_OK {
        return Err("PushLocalFrame failed".to_string());
    }
    let classes = match unsafe { jvmti.get_loaded_classes() } {
        Ok(classes) => classes,
        Err(err) => {
            unsafe { env.pop_local_frame(null_mut()) };
            return Err(format!("GetLoadedClasses failed: {}", unsafe { jvmti.error_name(err) }));
        }
    };
    let mut found = false;
    let mut loader = null_mut();
    for cls in classes {
        let Some(sig) = (unsafe { jvmti.get_class_signature(cls) }) else {
            continue;
        };
        if sig == "Lnet/minecraft/client/main/Main;" || sig == "Lnet/minecraft/server/Main;" {
            loader = unsafe { jvmti.get_class_loader(cls) }.unwrap_or(null_mut());
            found = true;
            break;
        }
    }
    let result = unsafe { env.pop_local_frame(loader) };
    if !found {
        return Err("java.lang.IllegalStateException: no Minecraft in this JVM".to_string());
    }
    Ok(result)
}

/// Extracts `lib/` (except `lib/native/`) from `jar` into a temporary directory scheduled for exit cleanup.
///
/// @agent gemini-4-neon
unsafe fn unpack_lib(env: Env, jar: &Path) -> Result<PathBuf, String> {
    let seq = UNPACK_COUNTER.fetch_add(1, Ordering::Relaxed);
    let target = env::temp_dir().join(format!("modloader-{}-{seq}", process::id()));
    unpack_lib_into(jar, &target, &mut |path| unsafe { register_delete_on_exit(env, path) })?;
    Ok(target)
}

/// Extracts `lib/` (except `lib/native/`) from `jar` into `target`, notifying `on_created` in parent-first order.
///
/// @agent gemini-4-neon
pub(crate) fn unpack_lib_into(jar: &Path, target: &Path, on_created: &mut impl FnMut(&Path)) -> Result<(), String> {
    let file = File::open(jar).map_err(|e| format!("cannot open {}: {e}", jar.display()))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("cannot read zip {}: {e}", jar.display()))?;

    fs::create_dir_all(target).map_err(|e| format!("cannot create {}: {e}", target.display()))?;
    on_created(target);

    let mut names: Vec<String> = Vec::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| format!("cannot read zip entry {i}: {e}"))?;
        let name = entry.name().to_string();
        if name.starts_with("lib/") && name != "lib/" && !name.starts_with("lib/native/") {
            names.push(name);
        }
    }
    names.sort();

    let mut created_dirs: HashSet<PathBuf> = HashSet::new();
    created_dirs.insert(target.to_path_buf());

    for name in names {
        let rel = &name["lib/".len()..];
        let rel_path = Path::new(rel);
        if rel_path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
        {
            return Err(format!("unsafe archive path: {name}"));
        }
        let dest = target.join(rel_path);
        if name.ends_with('/') {
            ensure_dir_tracked(target, &dest, &mut created_dirs, on_created)?;
        } else {
            if let Some(parent) = dest.parent() {
                ensure_dir_tracked(target, parent, &mut created_dirs, on_created)?;
            }
            let mut entry = archive
                .by_name(&name)
                .map_err(|e| format!("cannot read {name}: {e}"))?;
            let mut out = File::create(&dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
            copy(&mut entry, &mut out).map_err(|e| format!("cannot unpack {name}: {e}"))?;
            on_created(&dest);
        }
    }
    Ok(())
}

/// Creates `dir` and notifies `on_created` for each newly created directory in parent-first order.
///
/// @agent gemini-4-neon
fn ensure_dir_tracked(
    root: &Path,
    dir: &Path,
    tracked: &mut HashSet<PathBuf>,
    on_created: &mut impl FnMut(&Path),
) -> Result<(), String> {
    if tracked.contains(dir) {
        return Ok(());
    }
    let mut missing = Vec::new();
    let mut cursor = dir.to_path_buf();
    while !tracked.contains(&cursor) && cursor != root {
        missing.push(cursor.clone());
        let Some(parent) = cursor.parent() else {
            break;
        };
        cursor = parent.to_path_buf();
    }
    missing.reverse();
    for path in missing {
        fs::create_dir_all(&path).map_err(|e| format!("cannot create {}: {e}", path.display()))?;
        on_created(&path);
        tracked.insert(path);
    }
    Ok(())
}

/// @agent gemini-4-neon
unsafe fn register_delete_on_exit(env: Env, path: &Path) {
    let Some(text) = path.to_str() else {
        return;
    };
    let file_cls = unsafe { env.find_class(c"java/io/File") };
    if file_cls.is_null() {
        unsafe { env.exception_clear() };
        return;
    }
    let ctor = unsafe { env.get_method_id(file_cls, c"<init>", c"(Ljava/lang/String;)V") };
    let delete_on_exit = unsafe { env.get_method_id(file_cls, c"deleteOnExit", c"()V") };
    if !ctor.is_null() && !delete_on_exit.is_null() {
        let s = unsafe { env.new_string_utf(text) };
        let file = unsafe { env.new_object(file_cls, ctor, &[JValue::obj(s)]) };
        if !file.is_null() && !unsafe { env.exception_check() } {
            unsafe { env.call_void_method(file, delete_on_exit, &[]) };
        }
        unsafe { env.delete_local_ref(file) };
        unsafe { env.delete_local_ref(s) };
    }
    unsafe { env.exception_clear() };
    unsafe { env.delete_local_ref(file_cls) };
}

/// @agent gemini-4-neon
unsafe fn path_to_java_url(env: Env, path: &Path) -> Result<jobject, String> {
    let text = path.to_str().ok_or_else(|| format!("non-UTF-8 path: {}", path.display()))?;
    let file_cls = unsafe { env.find_class(c"java/io/File") };
    let ctor = unsafe { env.get_method_id(file_cls, c"<init>", c"(Ljava/lang/String;)V") };
    let to_uri = unsafe { env.get_method_id(file_cls, c"toURI", c"()Ljava/net/URI;") };
    let s = unsafe { env.new_string_utf(text) };
    let file = unsafe { env.new_object(file_cls, ctor, &[JValue::obj(s)]) };
    let uri = unsafe { env.call_object_method(file, to_uri, &[]) };
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }
    let uri_cls = unsafe { env.find_class(c"java/net/URI") };
    let to_url = unsafe { env.get_method_id(uri_cls, c"toURL", c"()Ljava/net/URL;") };
    let url = unsafe { env.call_object_method(uri, to_url, &[]) };
    unsafe {
        env.delete_local_ref(uri_cls);
        env.delete_local_ref(uri);
        env.delete_local_ref(file);
        env.delete_local_ref(s);
        env.delete_local_ref(file_cls);
    }
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }
    Ok(url)
}

/// @agent gemini-4-neon
unsafe fn path_to_java_path(env: Env, path: &Path) -> Result<jobject, String> {
    let text = path.to_str().ok_or_else(|| format!("non-UTF-8 path: {}", path.display()))?;
    let path_cls = unsafe { env.find_class(c"java/nio/file/Path") };
    let str_cls = unsafe { env.find_class(c"java/lang/String") };
    let of = unsafe {
        env.get_static_method_id(
            path_cls,
            c"of",
            c"(Ljava/lang/String;[Ljava/lang/String;)Ljava/nio/file/Path;",
        )
    };
    let s = unsafe { env.new_string_utf(text) };
    let empty = unsafe { env.new_object_array(0, str_cls, null_mut()) };
    let java_path = unsafe { env.call_static_object_method(path_cls, of, &[JValue::obj(s), JValue::obj(empty)]) };
    unsafe {
        env.delete_local_ref(empty);
        env.delete_local_ref(s);
        env.delete_local_ref(str_cls);
        env.delete_local_ref(path_cls);
    }
    if let Some(exc) = unsafe { env.take_exception() } {
        return Err(exc);
    }
    Ok(java_path)
}

/// @agent gemini-4-neon
pub(crate) fn first_jar(dir: &Path) -> Result<PathBuf, String> {
    sorted_jars(dir)?
        .into_iter()
        .next()
        .ok_or_else(|| format!("no jar in {}", dir.display()))
}

/// @agent gemini-4-neon
pub(crate) fn sorted_jars(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut jars = Vec::new();
    let entries = fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?.path();
        if path.is_file() {
            jars.push(path);
        }
    }
    jars.sort();
    Ok(jars)
}

/// @agent gemini-4-neon
fn path_to_cstring(path: &Path) -> Result<CString, String> {
    let text = path.to_str().ok_or_else(|| format!("non-UTF-8 path: {}", path.display()))?;
    CString::new(text).map_err(|e| format!("invalid path {text}: {e}"))
}
