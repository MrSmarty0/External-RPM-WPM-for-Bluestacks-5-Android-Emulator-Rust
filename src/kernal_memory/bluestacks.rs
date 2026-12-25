use std::sync::{OnceLock, RwLock};
use std::thread::sleep;
use std::time::Duration;

use super::bstk_memory::{global_bstk_memory, BstkMemory};
use super::kernel_structs::{kernel, utility_bstk};

mod offsets {
    pub const VMA_VM_START: u64 = 0x0;
    pub const VMA_VM_NEXT: u64 = 0x10;
    pub const VMA_VM_FILE: u64 = 0xA0;
}

#[inline]
fn log_verbose(verbose: bool, message: &str) {
    if verbose {
        println!("{message}");
    }
}

#[derive(Clone, Debug, Default)]
struct GuestTask {
    task: u64,
    mm: u64,
    pid: u32,
    tgid: u32,
    comm: String,
    cmdline: String,
}

#[derive(Default)]
pub struct Bluestacks {
    package_name_value: String,
    task_value: GuestTask,
    guest_cr3_value: u64,
}

impl Bluestacks {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn setup(&mut self, package_name: &str, verbose: bool) -> bool {
        self.package_name_value = package_name.to_string();
        self.task_value = GuestTask::default();
        self.guest_cr3_value = 0;

        const SETUP_ATTEMPTS: i32 = 20;
        const SETUP_DELAY_MS: u64 = 500;

        if let Ok(mut mem) = global_bstk_memory().write() {
            mem.destroy();
        }

        for attempt in 0..SETUP_ATTEMPTS {
            log_verbose(verbose, &format!("[bstk] setup attempt {}", attempt + 1));

            let setup_ok = if let Ok(mut mem) = global_bstk_memory().write() {
                mem.clear_cr3();
                mem.setup(verbose)
            } else {
                false
            };

            if setup_ok {
                log_verbose(verbose, "[bstk] memory setup ok");
                if let Ok(mem) = global_bstk_memory().read() {
                    if let Some(found_task) = Self::find_task(&mem, package_name, verbose) {
                        if package_name == "auto" || package_name.is_empty() {
                            if utility_bstk::contains_case_insensitive(
                                &found_task.cmdline,
                                "com.dts.freefiremax",
                            ) || utility_bstk::contains_case_insensitive(
                                &found_task.comm,
                                "freefiremax",
                            ) {
                                self.package_name_value = "com.dts.freefiremax".to_string();
                            } else {
                                self.package_name_value = "com.dts.freefireth".to_string();
                            }
                        }

                        log_verbose(
                            verbose,
                            &format!(
                                "[bstk] task ok pid={} pkg={} mm={} comm={} cmdline={}",
                                found_task.pid,
                                self.package_name_value,
                                utility_bstk::hex(found_task.mm),
                                found_task.comm,
                                found_task.cmdline
                            ),
                        );

                        let cr3 = mem.get_cr3(found_task.mm, verbose);
                        if cr3 != 0 {
                            log_verbose(verbose, &format!("[bstk] cr3={}", utility_bstk::hex(cr3)));
                            self.task_value = found_task;
                            self.guest_cr3_value = cr3;
                            drop(mem);
                            if let Ok(mut mem_w) = global_bstk_memory().write() {
                                mem_w.set_cr3(cr3);
                            }
                            return true;
                        }
                        log_verbose(verbose, "[bstk] cr3 read failed");
                    } else {
                        log_verbose(verbose, "[bstk] task not found");
                    }
                }
            } else {
                log_verbose(verbose, "[bstk] memory setup failed");
            }

            if let Ok(mut mem) = global_bstk_memory().write() {
                mem.destroy();
            }

            if attempt + 1 < SETUP_ATTEMPTS {
                sleep(Duration::from_millis(SETUP_DELAY_MS));
            }
        }

        self.package_name_value.clear();
        self.task_value = GuestTask::default();
        self.guest_cr3_value = 0;
        false
    }

    pub fn destroy(&mut self) {
        self.package_name_value.clear();
        self.task_value = GuestTask::default();
        self.guest_cr3_value = 0;
        if let Ok(mut mem) = global_bstk_memory().write() {
            mem.destroy();
        }
    }

    pub fn get_cr3(&self) -> u64 {
        self.guest_cr3_value
    }

    pub fn detected_package(&self) -> &str {
        &self.package_name_value
    }

    pub fn get_module_base(
        &self,
        module_name: &str,
        map_index: usize,
        verbose: bool,
    ) -> u64 {
        if self.task_value.mm == 0 || self.guest_cr3_value == 0 || map_index == 0 {
            return 0;
        }

        let Ok(mem) = global_bstk_memory().read() else {
            return 0;
        };

        const MAX_VMAS: usize = 8192;
        let Some(mut current_vma) = mem.read_kernel::<u64>(
            self.task_value.mm + core::mem::offset_of!(kernel::GuestMmStruct, mmap) as u64,
            verbose,
        ) else {
            return 0;
        };

        let mut seen_vmas = Vec::<u64>::new();
        let mut module_bases = Vec::<u64>::new();
        let mut matched_file = 0u64;

        while current_vma != 0 && seen_vmas.len() < MAX_VMAS {
            if seen_vmas.contains(&current_vma) {
                break;
            }
            seen_vmas.push(current_vma);

            let Some(vm_start) =
                mem.read_kernel::<u64>(current_vma + offsets::VMA_VM_START, verbose)
            else {
                break;
            };
            let Some(vm_next) = mem.read_kernel::<u64>(current_vma + offsets::VMA_VM_NEXT, verbose)
            else {
                break;
            };
            let Some(vm_file) = mem.read_kernel::<u64>(current_vma + offsets::VMA_VM_FILE, verbose)
            else {
                break;
            };

            if vm_file != 0 {
                let file_name = Self::read_file_name(&mem, vm_file, verbose);
                let file_match = utility_bstk::matches_library_name(&file_name, module_name);
                if file_match && matched_file == 0 {
                    matched_file = vm_file;
                }
                if file_match || (matched_file != 0 && vm_file == matched_file) {
                    if !module_bases.contains(&vm_start) {
                        module_bases.push(vm_start);
                    }
                }
            }

            if vm_next == 0 || vm_next == current_vma {
                break;
            }
            current_vma = vm_next;
        }

        if module_bases.len() < map_index {
            0
        } else {
            module_bases[map_index - 1]
        }
    }

    fn read_task(mem: &BstkMemory, task: u64, verbose: bool) -> Option<GuestTask> {
        let mm = mem.read_kernel::<u64>(
            task + core::mem::offset_of!(kernel::GuestTaskStruct, mm) as u64,
            verbose,
        )?;
        let pid = mem.read_kernel::<u32>(
            task + core::mem::offset_of!(kernel::GuestTaskStruct, pid) as u64,
            verbose,
        )?;
        let tgid = mem.read_kernel::<u32>(
            task + core::mem::offset_of!(kernel::GuestTaskStruct, tgid) as u64,
            verbose,
        )?;

        let comm = Self::read_task_comm(mem, task, verbose);
        if comm.is_empty() {
            return None;
        }

        let mut cmdline = String::new();
        if mm != 0 && utility_bstk::is_likely_guest_kernel_pointer(mm) {
            let task_cr3 = mem.get_cr3(mm, verbose);
            if task_cr3 != 0 {
                cmdline = Self::read_task_cmdline(mem, mm, task_cr3, verbose);
            }
        }

        Some(GuestTask {
            task,
            mm,
            pid,
            tgid,
            comm,
            cmdline,
        })
    }

    fn read_task_comm(mem: &BstkMemory, task: u64, verbose: bool) -> String {
        let mut comm = [0u8; 16];
        if !mem.read_kernel_bytes(
            task + core::mem::offset_of!(kernel::GuestTaskStruct, comm) as u64,
            &mut comm,
            verbose,
        ) {
            return String::new();
        }
        let len = utility_bstk::bounded_str_len(&comm, comm.len());
        utility_bstk::sanitize_guest_string(String::from_utf8_lossy(&comm[..len]).into_owned())
    }

    fn read_task_cmdline(
        mem: &BstkMemory,
        mm: u64,
        guest_cr3: u64,
        verbose: bool,
    ) -> String {
        let Some(arg_start) = mem.read_kernel::<u64>(
            mm + core::mem::offset_of!(kernel::GuestMmStruct, arg_start) as u64,
            verbose,
        ) else {
            return String::new();
        };
        let Some(arg_end) = mem.read_kernel::<u64>(
            mm + core::mem::offset_of!(kernel::GuestMmStruct, arg_end) as u64,
            verbose,
        ) else {
            return String::new();
        };
        if arg_start == 0 || arg_end == 0 || arg_end <= arg_start {
            return String::new();
        }

        let span = (arg_end - arg_start).min(0x2000) as usize;
        if span == 0 {
            return String::new();
        }

        let mut data = vec![0u8; span];
        if !mem.read_user_bytes(guest_cr3, arg_start, &mut data, verbose) {
            return String::new();
        }

        let len = utility_bstk::bounded_str_len(&data, data.len());
        utility_bstk::sanitize_guest_string(String::from_utf8_lossy(&data[..len]).into_owned())
    }

    fn read_kernel_string(
        mem: &BstkMemory,
        address: u64,
        max_length: usize,
        verbose: bool,
    ) -> String {
        if address == 0 || max_length == 0 {
            return String::new();
        }
        let mut data = vec![0u8; max_length];
        if !mem.read_kernel_bytes(address, &mut data, verbose) {
            return String::new();
        }
        let len = utility_bstk::bounded_str_len(&data, max_length);
        utility_bstk::sanitize_guest_string(String::from_utf8_lossy(&data[..len]).into_owned())
    }

    fn read_dentry_name(mem: &BstkMemory, dentry: u64, verbose: bool) -> String {
        let Some(guest_dentry) = mem.read_kernel::<kernel::GuestDentry>(dentry, verbose) else {
            return String::new();
        };

        if guest_dentry.d_name.len > 0
            && guest_dentry.d_name.len <= 256
            && guest_dentry.d_name.name != 0
        {
            let exact_name = Self::read_kernel_string(
                mem,
                guest_dentry.d_name.name,
                guest_dentry.d_name.len as usize,
                verbose,
            );
            if !exact_name.is_empty() {
                return exact_name;
            }
        }

        let len =
            utility_bstk::bounded_str_len(&guest_dentry.d_iname, guest_dentry.d_iname.len());
        utility_bstk::sanitize_guest_string(
            String::from_utf8_lossy(&guest_dentry.d_iname[..len]).into_owned(),
        )
    }

    fn read_file_name(mem: &BstkMemory, file: u64, verbose: bool) -> String {
        let Some(guest_file) = mem.read_kernel::<kernel::GuestFile>(file, verbose) else {
            return String::new();
        };
        if guest_file.f_path.dentry == 0 {
            return String::new();
        }
        Self::read_dentry_name(mem, guest_file.f_path.dentry, verbose)
    }

    fn score_task(task: &GuestTask, package_name: &str) -> i32 {
        if package_name == "auto" || package_name.is_empty() {
            let s_max = Self::score_task(task, "com.dts.freefiremax");
            let s_th = Self::score_task(task, "com.dts.freefireth");
            return s_max.max(s_th);
        }

        let mut score = 0i32;

        if !task.cmdline.is_empty() {
            if utility_bstk::equals_case_insensitive(&task.cmdline, package_name) {
                score = score.max(100);
            } else if utility_bstk::contains_case_insensitive(&task.cmdline, package_name) {
                score = score.max(90);
            } else if utility_bstk::contains_case_insensitive(package_name, &task.cmdline) {
                score = score.max(80);
            }
        }

        if utility_bstk::equals_case_insensitive(&task.comm, package_name) {
            score = score.max(60);
        } else if utility_bstk::matches_task_name(&task.comm, package_name) {
            score = score.max(50);
        }

        if task.pid == task.tgid && score > 0 {
            score += 1;
        }

        score
    }

    fn find_task(mem: &BstkMemory, package_name: &str, verbose: bool) -> Option<GuestTask> {
        const MAX_TASKS: usize = 4096;
        let tasks_offset = core::mem::offset_of!(kernel::GuestTaskStruct, tasks) as u64;
        let init_tasks_head = kernel::INIT_TASK + tasks_offset;

        let init_tasks_next = mem.read_kernel::<u64>(
            init_tasks_head + core::mem::offset_of!(kernel::GuestListHead, next) as u64,
            verbose,
        )?;
        let init_tasks_prev = mem.read_kernel::<u64>(
            init_tasks_head + core::mem::offset_of!(kernel::GuestListHead, prev) as u64,
            verbose,
        )?;

        let mut seen_heads = Vec::<u64>::new();
        let mut best_task = GuestTask::default();
        let mut best_score = 0i32;

        let mut walk = |start_head: u64, reverse: bool| {
            let mut current_head = start_head;
            while current_head != 0
                && current_head != init_tasks_head
                && seen_heads.len() < MAX_TASKS
            {
                if current_head < tasks_offset {
                    break;
                }
                if seen_heads.contains(&current_head) {
                    break;
                }
                seen_heads.push(current_head);

                if let Some(current_task) =
                    Self::read_task(mem, current_head - tasks_offset, verbose)
                {
                    if current_task.mm != 0
                        && utility_bstk::is_likely_guest_kernel_pointer(current_task.mm)
                    {
                        let current_score = Self::score_task(&current_task, package_name);
                        if current_score > best_score {
                            log_verbose(
                                verbose,
                                &format!(
                                    "[bstk] best task pid={} score={} comm={} cmdline={}",
                                    current_task.pid,
                                    current_score,
                                    current_task.comm,
                                    current_task.cmdline
                                ),
                            );
                            best_score = current_score;
                            best_task = current_task;
                        }
                    }
                }

                let link_offset = if reverse {
                    core::mem::offset_of!(kernel::GuestListHead, prev) as u64
                } else {
                    core::mem::offset_of!(kernel::GuestListHead, next) as u64
                };
                let Some(next_head) = mem.read_kernel::<u64>(current_head + link_offset, false)
                else {
                    break;
                };
                if next_head == 0 || next_head == current_head {
                    break;
                }
                current_head = next_head;
            }
        };

        walk(init_tasks_next, false);
        walk(init_tasks_prev, true);

        if best_score == 0
            || best_task.mm == 0
            || !utility_bstk::is_likely_guest_kernel_pointer(best_task.mm)
        {
            return None;
        }

        Some(best_task)
    }
}

static GLOBAL_BLUESTACKS: OnceLock<RwLock<Bluestacks>> = OnceLock::new();

pub fn global_bluestacks() -> &'static RwLock<Bluestacks> {
    GLOBAL_BLUESTACKS.get_or_init(|| RwLock::new(Bluestacks::new()))
}
