//! java.lang.Module's natives, through which initPhase2 tells the VM the
//! module graph (HotSpot's JVM_DefineModule, JVM_AddReadsModule,
//! JVM_AddModuleExports...), and BootLoader's. module.rs keeps the graph.
use super::{Native, r};

const MODULE: &str = "java/lang/Module";
const BOOT_LOADER: &str = "jdk/internal/loader/BootLoader";

pub(super) fn lookup(class: &str, name: &str, _desc: &str) -> Option<Native> {
    let f: Native = match (class, name) {
        (MODULE, "defineModule0") => |vm, _, a| {
            vm.define_module(r(a[0]), a[1] != 0, r(a[3]), r(a[4]))?;
            Ok(0)
        },
        (MODULE, "addReads0") => |vm, _, a| {
            vm.add_reads(r(a[0]), r(a[1]));
            Ok(0)
        },
        (MODULE, "addExports0") => |vm, _, a| {
            vm.add_exports(r(a[0]), r(a[1]), Some(r(a[2])), false);
            Ok(0)
        },
        (MODULE, "addExportsToAll0") => |vm, _, a| {
            vm.add_exports(r(a[0]), r(a[1]), None, false);
            Ok(0)
        },
        (MODULE, "addExportsToAllUnnamed0") => |vm, _, a| {
            vm.add_exports(r(a[0]), r(a[1]), None, true);
            Ok(0)
        },
        // BootLoader's static initializer gives the boot loader its
        // unnamed module; classes the boot loader finds outside every
        // named module belong to it (Modules::set_bootloader_unnamed_module).
        (BOOT_LOADER, "setBootLoaderUnnamedModule0") => |vm, _, a| {
            vm.mods().boot_unnamed = r(a[0]);
            Ok(0)
        },
        // The packages of the boot loader's modules, for Package objects.
        (BOOT_LOADER, "getSystemPackageNames") => |vm, _, _| {
            let mut names: Vec<String> = vm
                .mods()
                .packages
                .keys()
                .filter(|k| k.0 == 0)
                .map(|k| k.1.clone())
                .collect();
            names.sort();
            let mut refs = Vec::new();
            for n in names {
                refs.push(vm.new_string(&n)?);
            }
            Ok(u64::from(vm.new_ref_array("java/lang/String", &refs)?))
        },
        (BOOT_LOADER, "getSystemPackageLocation") => |vm, _, a| {
            let p = vm.string(r(a[0])).replace('.', "/");
            let m = vm.mods().boot_module_of(&p);
            match m {
                Some(m) => Ok(u64::from(vm.new_string(&format!("jrt:/{m}"))?)),
                None => Ok(0),
            }
        },
        _ => return None,
    };
    Some(f)
}
