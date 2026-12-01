//! java.lang.Class objects. HotSpot calls them mirrors: the Java side of
//! a class the VM keeps in its own structures. The VM makes them (Class
//! has no constructor anyone calls) and links each to its class through
//! a field it injects, `Class.klass`. cortado makes a class's mirror the
//! first time something asks for it, where HotSpot makes one for every
//! class it loads.
use crate::abort::Abort;
use crate::class::{ClassId, Loader};
use crate::heap::Ref;
use crate::object::Kind;
use crate::runtime::Vm;

pub(crate) const CLASS: &str = "java/lang/Class";

/// The primitive types and their names, as Class.getPrimitiveClass
/// knows them; `V` is void.
pub(crate) const PRIMITIVES: [(char, &str); 9] = [
    ('Z', "boolean"),
    ('B', "byte"),
    ('C', "char"),
    ('S', "short"),
    ('I', "int"),
    ('J', "long"),
    ('F', "float"),
    ('D', "double"),
    ('V', "void"),
];

impl Vm {
    /// The Class object of class `id`.
    pub(crate) fn mirror(&mut self, id: ClassId) -> Result<Ref, Abort> {
        let m = self.classes[id].mirror.get();
        if m != 0 {
            return Ok(m);
        }
        let r = self.new_mirror()?;
        // klass holds the class table index plus one, so that 0 means
        // "no class", as a null Klass* does for a primitive type.
        let klass = self.off(CLASS, "klass");
        self.heap.put::<i64>(r, klass, id as i64 + 1);
        self.set_mirror_module(r, id);
        if let Some(a) = self.classes[id].array {
            let component = match a.component {
                Some(c) => self.mirror(c)?,
                None => self.primitive_mirror(a.elem.letter())?,
            };
            let at = self.off(CLASS, "componentType");
            self.heap.put_ref(r, at, component);
        }
        // Chapter 15: published when complete, and only once; a thread
        // that made one too late uses the first.
        match self.classes[id].mirror.compare_exchange(0, r) {
            Ok(_) => Ok(r),
            Err(first) => Ok(first),
        }
    }

    /// An object of class Class, not yet tied to anything.
    fn new_mirror(&mut self) -> Result<Ref, Abort> {
        let class = self.load_with(Loader::Boot, CLASS)?;
        self.link(class)?;
        self.new_object(class)
    }

    /// The Class object of a primitive type (`I`) or void (`V`).
    pub(crate) fn primitive_mirror(
        &mut self,
        letter: char,
    ) -> Result<Ref, Abort> {
        let find =
            |p: &[(char, Ref)]| p.iter().find(|p| p.0 == letter).map(|p| p.1);
        if let Some(r) = find(&self.primitives.lock().unwrap()) {
            return Ok(r);
        }
        let r = self.new_mirror()?;
        let at = self.off(CLASS, "module");
        let java_base = self.mods().java_base;
        self.heap.put_ref(r, at, java_base);
        // Another thread may have made it meanwhile: the first counts.
        let mut p = self.primitives.lock().unwrap();
        if let Some(r) = find(&p) {
            return Ok(r);
        }
        p.push((letter, r));
        Ok(r)
    }

    /// The class a Class object stands for; None for a primitive type.
    pub(crate) fn class_of_mirror(&self, m: Ref) -> Option<ClassId> {
        let k = self.heap.get::<i64>(m, self.off(CLASS, "klass"));
        (k > 0).then(|| (k - 1) as ClassId)
    }

    /// The descriptor letter of a primitive type's Class object.
    pub(crate) fn primitive_of(&self, m: Ref) -> Option<char> {
        let p = self.primitives.lock().unwrap();
        p.iter().find(|p| p.1 == m).map(|p| p.0)
    }

    /// Class.getName's text: `java.lang.String`, `[I`, `int`.
    pub(crate) fn mirror_name(&self, m: Ref) -> String {
        match self.class_of_mirror(m) {
            // A hidden class's name, `Name+0x...` inside the VM, is
            // `Name/0x...` outside it, as in HotSpot.
            Some(id) => {
                self.classes[id].name.replace('/', ".").replace('+', "/")
            }
            None => {
                let c = self.primitive_of(m).unwrap_or('V');
                let n = PRIMITIVES.iter().find(|p| p.0 == c);
                n.map_or("void", |p| p.1).to_string()
            }
        }
    }

    /// The class of object `r`.
    pub(crate) fn class_id_of(&self, r: Ref) -> ClassId {
        self.heap.get::<u32>(r, crate::object::CLASS) as ClassId
    }
}

/// The element kind of a primitive array type's letter.
pub(crate) fn kind_of(letter: char) -> Option<Kind> {
    Some(match letter {
        'Z' => Kind::Boolean,
        'B' => Kind::Byte,
        'C' => Kind::Char,
        'S' => Kind::Short,
        'I' => Kind::Int,
        'J' => Kind::Long,
        'F' => Kind::Float,
        'D' => Kind::Double,
        _ => return None,
    })
}
