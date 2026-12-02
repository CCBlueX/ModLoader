//! macOS: a Mach thread creates a pthread, which loads the agent and tail-calls its entry point.

#![allow(deprecated)]

use std::ffi::CStr;
use std::io;

use libc::{
    RTLD_DEFAULT, VM_FLAGS_ANYWHERE, VM_PROT_EXECUTE, VM_PROT_READ, VM_PROT_WRITE, boolean_t, c_int, dlsym,
    kern_return_t, mach_port_t, mach_task_self, mach_vm_address_t, mach_vm_size_t, task_for_pid,
};

use crate::namespace::Namespace;

unsafe extern "C" {
    fn mach_vm_allocate(
        task: mach_port_t,
        address: *mut mach_vm_address_t,
        size: mach_vm_size_t,
        flags: c_int,
    ) -> kern_return_t;
    fn mach_vm_deallocate(task: mach_port_t, address: mach_vm_address_t, size: mach_vm_size_t) -> kern_return_t;
    fn mach_vm_write(task: mach_port_t, address: mach_vm_address_t, data: usize, count: u32) -> kern_return_t;
    fn mach_vm_protect(
        task: mach_port_t,
        address: mach_vm_address_t,
        size: mach_vm_size_t,
        set_maximum: boolean_t,
        protection: c_int,
    ) -> kern_return_t;
    fn thread_create_running(
        task: mach_port_t,
        flavor: c_int,
        state: *const u32,
        state_count: u32,
        thread: *mut mach_port_t,
    ) -> kern_return_t;
    fn thread_terminate(thread: mach_port_t) -> kern_return_t;
    fn mach_port_deallocate(task: mach_port_t, name: mach_port_t) -> kern_return_t;
}

/// Owns the temporary Mach thread and pages until the agent answers.
///
/// @agent kimi-k3.1-pro
pub struct Injection {
    task: mach_port_t,
    thread: mach_port_t,
    code: mach_vm_address_t,
    code_size: mach_vm_size_t,
    stack: mach_vm_address_t,
    stack_size: mach_vm_size_t,
}

impl Drop for Injection {
    fn drop(&mut self) {
        unsafe {
            if self.thread != 0 {
                thread_terminate(self.thread);
                mach_port_deallocate(mach_task_self(), self.thread);
            }
            // The worker tail-calls the agent into pthread_exit, so its answer means no injected code is still running.
            if self.code != 0 {
                mach_vm_deallocate(self.task, self.code, self.code_size);
            }
            if self.stack != 0 {
                mach_vm_deallocate(self.task, self.stack, self.stack_size);
            }
            mach_port_deallocate(mach_task_self(), self.task);
        }
    }
}

/// Starts the Mach loader thread.
///
/// @agent kimi-k3.1-pro
pub fn start(game: &Namespace, library: &str, options: &str) -> io::Result<Injection> {
    let pid = game.host();
    let mut task = 0;
    check("task_for_pid", unsafe {
        task_for_pid(mach_task_self(), pid as c_int, &mut task)
    })?;
    let mut injection = Injection {
        task,
        thread: 0,
        code: 0,
        code_size: 0,
        stack: 0,
        stack_size: 0,
    };

    injection.code_size = page_aligned(library.len() + options.len() + 4096) as u64;
    check("mach_vm_allocate(code)", unsafe {
        mach_vm_allocate(task, &mut injection.code, injection.code_size, VM_FLAGS_ANYWHERE)
    })?;
    injection.stack_size = 0x10000;
    check("mach_vm_allocate(stack)", unsafe {
        mach_vm_allocate(task, &mut injection.stack, injection.stack_size, VM_FLAGS_ANYWHERE)
    })?;

    let code = arch::payload(injection.code, library, options)?;
    if code.len() as u64 > injection.code_size {
        return Err(io::Error::other("the native loader request is too large"));
    }
    check("mach_vm_write", unsafe {
        mach_vm_write(task, injection.code, code.as_ptr() as usize, code.len() as u32)
    })?;
    check("mach_vm_protect(code)", unsafe {
        mach_vm_protect(
            task,
            injection.code,
            injection.code_size,
            0,
            VM_PROT_READ | VM_PROT_EXECUTE,
        )
    })?;
    check("mach_vm_protect(stack)", unsafe {
        mach_vm_protect(
            task,
            injection.stack,
            injection.stack_size,
            0,
            VM_PROT_READ | VM_PROT_WRITE,
        )
    })?;
    arch::start(&mut injection)?;
    Ok(injection)
}

/// Looks up a libsystem function; processes share the dyld shared cache addresses.
///
/// @agent kimi-k3.1-pro
fn symbol(name: &CStr) -> io::Result<u64> {
    let address = unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) };
    if address.is_null() {
        Err(io::Error::other(format!("libsystem has no {}", name.to_string_lossy())))
    } else {
        Ok(address as u64)
    }
}

/// @agent kimi-k3.1-pro
fn check(operation: &str, status: kern_return_t) -> io::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!("{operation} failed with Mach error {status}")))
    }
}

/// @agent kimi-k3.1-pro
fn page_aligned(size: usize) -> usize {
    (size + 0x3fff) & !0x3fff
}

#[cfg(target_arch = "aarch64")]
mod arch {
    use std::ffi::CString;
    use std::io;
    use std::mem;

    use libc::{c_int, mach_port_t};

    use super::{Injection, check, symbol, thread_create_running};

    const ARM_THREAD_STATE64: c_int = 6;
    // In 32-bit words, as the kernel counts thread state: 68.
    const ARM_THREAD_STATE64_COUNT: u32 = (mem::size_of::<ThreadState>() / 4) as u32;

    /// @agent kimi-k3.1-pro
    #[repr(C)]
    struct ThreadState {
        x: [u64; 29],
        fp: u64,
        lr: u64,
        sp: u64,
        pc: u64,
        cpsr: u32,
        pad: u32,
    }

    /// @agent kimi-k3.1-pro
    pub fn payload(base: u64, library: &str, options: &str) -> io::Result<Vec<u8>> {
        fn emit(code: &mut Vec<u8>, instruction: u32) {
            code.extend_from_slice(&instruction.to_le_bytes());
        }
        fn load(
            code: &mut Vec<u8>,
            literals: &mut Vec<u64>,
            loads: &mut Vec<(usize, usize, u8)>,
            register: u8,
            value: u64,
        ) {
            let instruction = code.len();
            emit(code, 0);
            let literal = literals.len();
            literals.push(value);
            loads.push((instruction, literal, register));
        }

        let mut code = Vec::new();
        let mut literals = Vec::new();
        let mut loads = Vec::new();
        let pthread_create = symbol(c"pthread_create_from_mach_thread")?;
        let dlopen = symbol(c"dlopen")?;
        let dlsym = symbol(c"dlsym")?;
        let pthread_exit = symbol(c"pthread_exit")?;

        emit(&mut code, 0xd10083ff); // sub sp, sp, #32
        emit(&mut code, 0xa9017bfd); // stp x29, x30, [sp, #16]
        emit(&mut code, 0x910003e0); // mov x0, sp
        emit(&mut code, 0xaa1f03e1); // mov x1, xzr
        load(&mut code, &mut literals, &mut loads, 2, 0);
        let worker_literal = literals.len() - 1;
        emit(&mut code, 0xaa1f03e3); // mov x3, xzr
        load(&mut code, &mut literals, &mut loads, 4, pthread_create);
        emit(&mut code, 0xd63f0080); // blr x4
        emit(&mut code, 0x14000000); // b .

        let worker = code.len();
        load(&mut code, &mut literals, &mut loads, 0, 0);
        let library_literal = literals.len() - 1;
        emit(&mut code, 0xd2800041); // mov x1, #2 (RTLD_NOW)
        load(&mut code, &mut literals, &mut loads, 2, dlopen);
        emit(&mut code, 0xd63f0040); // blr x2
        let missing_library = code.len();
        emit(&mut code, 0);
        load(&mut code, &mut literals, &mut loads, 1, 0);
        let symbol_literal = literals.len() - 1;
        load(&mut code, &mut literals, &mut loads, 2, dlsym);
        emit(&mut code, 0xd63f0040); // blr x2
        let missing_entry = code.len();
        emit(&mut code, 0);
        emit(&mut code, 0xaa0003e2); // mov x2, x0
        load(&mut code, &mut literals, &mut loads, 0, 0);
        let options_literal = literals.len() - 1;
        load(&mut code, &mut literals, &mut loads, 30, pthread_exit);
        emit(&mut code, 0xd61f0040); // br x2

        let failed = code.len();
        emit(&mut code, 0xaa1f03e0); // mov x0, xzr
        load(&mut code, &mut literals, &mut loads, 30, pthread_exit);
        emit(&mut code, 0xd65f03c0); // ret

        for branch in [missing_library, missing_entry] {
            let offset = (failed - branch) as u32 / 4;
            let instruction = 0xb4000000 | (offset << 5);
            code[branch..branch + 4].copy_from_slice(&instruction.to_le_bytes());
        }
        while code.len() % 8 != 0 {
            code.push(0);
        }
        let pool = code.len();
        code.resize(pool + literals.len() * 8, 0);

        let library_offset = code.len();
        code.extend_from_slice(CString::new(library)?.as_bytes_with_nul());
        let symbol_offset = code.len();
        code.extend_from_slice(c"ModLoader_Load".to_bytes_with_nul());
        let options_offset = code.len();
        code.extend_from_slice(CString::new(options)?.as_bytes_with_nul());
        literals[worker_literal] = base + worker as u64;
        literals[library_literal] = base + library_offset as u64;
        literals[symbol_literal] = base + symbol_offset as u64;
        literals[options_literal] = base + options_offset as u64;

        for (instruction, literal, register) in loads {
            let offset = (pool + literal * 8 - instruction) as u32 / 4;
            let instruction_bytes = (0x58000000 | (offset << 5) | register as u32).to_le_bytes();
            code[instruction..instruction + 4].copy_from_slice(&instruction_bytes);
        }
        for (index, value) in literals.into_iter().enumerate() {
            let at = pool + index * 8;
            code[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        Ok(code)
    }

    /// @agent kimi-k3.1-pro
    /// @agent claude-opus-5-5
    pub fn start(injection: &mut Injection) -> io::Result<()> {
        let mut state: ThreadState = unsafe { mem::zeroed() };
        state.pc = injection.code;
        state.sp = injection.stack + injection.stack_size;
        state.fp = state.sp;
        let mut thread: mach_port_t = 0;
        check("thread_create_running", unsafe {
            thread_create_running(
                injection.task,
                ARM_THREAD_STATE64,
                (&state as *const ThreadState).cast(),
                ARM_THREAD_STATE64_COUNT,
                &mut thread,
            )
        })?;
        injection.thread = thread;
        Ok(())
    }
}

#[cfg(target_arch = "x86_64")]
mod arch {
    use std::ffi::CString;
    use std::io;
    use std::mem;

    use libc::{c_int, mach_port_t};

    use super::{Injection, check, symbol, thread_create_running};

    const X86_THREAD_STATE64: c_int = 4;
    const X86_THREAD_STATE64_COUNT: u32 = (mem::size_of::<ThreadState>() / 4) as u32;

    /// @agent kimi-k3.1-pro
    #[repr(C)]
    struct ThreadState {
        rax: u64,
        rbx: u64,
        rcx: u64,
        rdx: u64,
        rdi: u64,
        rsi: u64,
        rbp: u64,
        rsp: u64,
        r8: u64,
        r9: u64,
        r10: u64,
        r11: u64,
        r12: u64,
        r13: u64,
        r14: u64,
        r15: u64,
        rip: u64,
        rflags: u64,
        cs: u64,
        fs: u64,
        gs: u64,
    }

    /// @agent kimi-k3.1-pro
    pub fn payload(base: u64, library: &str, options: &str) -> io::Result<Vec<u8>> {
        fn immediate(code: &mut Vec<u8>, value: u64) -> usize {
            let at = code.len();
            code.extend_from_slice(&value.to_le_bytes());
            at
        }
        fn address(code: &mut Vec<u8>, register: u8, value: u64) -> usize {
            code.extend_from_slice(&[0x48, 0xb8 + register]);
            immediate(code, value)
        }

        let pthread_create = symbol(c"pthread_create_from_mach_thread")?;
        let dlopen = symbol(c"dlopen")?;
        let dlsym = symbol(c"dlsym")?;
        let pthread_exit = symbol(c"pthread_exit")?;
        let mut code = Vec::new();
        code.extend_from_slice(&[0x48, 0x83, 0xec, 0x20]); // sub rsp, 32
        code.extend_from_slice(&[0x48, 0x89, 0xe7]); // mov rdi, rsp
        code.extend_from_slice(&[0x31, 0xf6]); // xor esi, esi
        code.extend_from_slice(&[0x48, 0xba]);
        let worker_address = immediate(&mut code, 0);
        code.extend_from_slice(&[0x31, 0xc9]); // xor ecx, ecx
        address(&mut code, 0, pthread_create);
        code.extend_from_slice(&[0xff, 0xd0]); // call rax
        code.extend_from_slice(&[0xeb, 0xfe]); // jmp .

        let worker = code.len();
        code.extend_from_slice(&[0x48, 0x83, 0xec, 0x08]); // sub rsp, 8
        code.extend_from_slice(&[0x48, 0xbf]);
        let library_address = immediate(&mut code, 0);
        code.extend_from_slice(&[0xbe, 0x02, 0x00, 0x00, 0x00]); // mov esi, RTLD_NOW
        address(&mut code, 0, dlopen);
        code.extend_from_slice(&[0xff, 0xd0]); // call rax
        code.extend_from_slice(&[0x48, 0x85, 0xc0]); // test rax, rax
        let missing_library = code.len();
        code.extend_from_slice(&[0x74, 0]);
        code.extend_from_slice(&[0x48, 0x89, 0xc7]); // mov rdi, rax
        code.extend_from_slice(&[0x48, 0xbe]);
        let symbol_address = immediate(&mut code, 0);
        address(&mut code, 0, dlsym);
        code.extend_from_slice(&[0xff, 0xd0]); // call rax
        code.extend_from_slice(&[0x48, 0x85, 0xc0]); // test rax, rax
        let missing_entry = code.len();
        code.extend_from_slice(&[0x74, 0]);
        code.extend_from_slice(&[0x49, 0x89, 0xc3]); // mov r11, rax
        code.extend_from_slice(&[0x48, 0xbf]);
        let options_address = immediate(&mut code, 0);
        address(&mut code, 0, pthread_exit);
        code.extend_from_slice(&[0x48, 0x83, 0xc4, 0x08]); // add rsp, 8
        code.extend_from_slice(&[0x48, 0x89, 0x04, 0x24]); // mov [rsp], rax
        code.extend_from_slice(&[0x41, 0xff, 0xe3]); // jmp r11

        let failed = code.len();
        code.extend_from_slice(&[0x48, 0x83, 0xc4, 0x08]); // add rsp, 8
        code.extend_from_slice(&[0x31, 0xff]); // xor edi, edi
        address(&mut code, 0, pthread_exit);
        code.extend_from_slice(&[0xff, 0xe0]); // jmp rax
        for branch in [missing_library, missing_entry] {
            code[branch + 1] = (failed - branch - 2) as u8;
        }

        let library_offset = code.len();
        code.extend_from_slice(CString::new(library)?.as_bytes_with_nul());
        let symbol_offset = code.len();
        code.extend_from_slice(c"ModLoader_Load".to_bytes_with_nul());
        let options_offset = code.len();
        code.extend_from_slice(CString::new(options)?.as_bytes_with_nul());
        for (at, value) in [
            (worker_address, base + worker as u64),
            (library_address, base + library_offset as u64),
            (symbol_address, base + symbol_offset as u64),
            (options_address, base + options_offset as u64),
        ] {
            code[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        Ok(code)
    }

    /// @agent kimi-k3.1-pro
    pub fn start(injection: &mut Injection) -> io::Result<()> {
        let mut state: ThreadState = unsafe { mem::zeroed() };
        state.rip = injection.code;
        state.rsp = injection.stack + injection.stack_size;
        state.rbp = state.rsp;
        let mut thread: mach_port_t = 0;
        check("thread_create_running", unsafe {
            thread_create_running(
                injection.task,
                X86_THREAD_STATE64,
                (&state as *const ThreadState).cast(),
                X86_THREAD_STATE64_COUNT,
                &mut thread,
            )
        })?;
        injection.thread = thread;
        Ok(())
    }
}
