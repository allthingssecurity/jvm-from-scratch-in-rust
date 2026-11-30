//! Attributes, code and annotations, printed as `javap -v -p` prints them
//! (com.sun.tools.javap.AttributeWriter, CodeWriter, AnnotationWriter).
use crate::print::{Javap, inner_modifiers};
use classfile::annotation::{Annotation, ElementValue, Target, TypeAnnotation};
use classfile::attribute::{Code, LocalVariable};
use classfile::bytecode::{self, Operand};
use classfile::jfmt;
use classfile::stackmap::{Frame, FrameKind, VType};
use classfile::{Attribute, Constant, Member, access, descriptor};

impl Javap<'_> {
    pub fn attributes(&mut self, attrs: &[Attribute], method: Option<&Member>) {
        for a in attrs {
            self.attribute(a, method);
        }
    }

    fn attribute(&mut self, a: &Attribute, method: Option<&Member>) {
        use Attribute as A;
        match a {
            A::ConstantValue(i) => {
                let v = self.constant(*i);
                self.out.line(&format!("ConstantValue: {v}"));
            }
            A::Code(c) => self.code(c, method),
            A::StackMapTable(frames) => self.stack_map(frames),
            A::Exceptions(v) => {
                let names: Vec<_> = v
                    .iter()
                    .map(|&i| {
                        self.cf
                            .pool
                            .class_name(i)
                            .unwrap_or("???")
                            .replace('/', ".")
                    })
                    .collect();
                self.out.line("Exceptions:");
                self.out.indent(1);
                self.out.line(&format!("throws {}", names.join(", ")));
                self.out.indent(-1);
            }
            A::InnerClasses(v) => {
                if !v.is_empty() {
                    self.out.line("InnerClasses:");
                    self.out.indent(1);
                }
                for ic in v {
                    let mut s = String::new();
                    for m in inner_modifiers(ic.access) {
                        s += m;
                        s += " ";
                    }
                    if ic.name != 0 {
                        s += &format!("#{}= ", ic.name);
                    }
                    s += &format!("#{}", ic.inner);
                    if ic.outer != 0 {
                        s += &format!(" of #{}", ic.outer);
                    }
                    s += ";";
                    let mut c = String::from("// ");
                    if ic.name != 0 {
                        c += &format!("{}=", self.utf8(ic.name));
                    }
                    c += &self.constant(ic.inner);
                    if ic.outer != 0 {
                        c += &format!(" of {}", self.constant(ic.outer));
                    }
                    self.out.print(&s);
                    self.out.tab();
                    self.out.line(&c);
                }
                if !v.is_empty() {
                    self.out.indent(-1);
                }
            }
            A::EnclosingMethod { class, method } => {
                let mut c = format!(
                    "// {}",
                    self.cf
                        .pool
                        .class_name(*class)
                        .unwrap_or("???")
                        .replace('/', ".")
                );
                if *method != 0 {
                    let n = self
                        .cf
                        .pool
                        .name_and_type(*method)
                        .map_or("???", |(n, _)| n);
                    c += &format!(".{n}");
                }
                self.out
                    .print(&format!("EnclosingMethod: #{class}.#{method}"));
                self.out.tab();
                self.out.line(&c);
            }
            A::Synthetic => self.out.line("Synthetic: true"),
            A::Deprecated => self.out.line("Deprecated: true"),
            A::Signature(i) => {
                let s = self.utf8(*i).to_string();
                self.out.print(&format!("Signature: #{i}"));
                self.out.tab();
                self.out.line(&format!("// {s}"));
            }
            A::SourceFile(i) => {
                let s = self.utf8(*i).to_string();
                self.out.line(&format!("SourceFile: \"{s}\""));
            }
            A::SourceDebugExtension(b) => {
                self.out.line("SourceDebugExtension:");
                self.out.indent(1);
                let text = String::from_utf8_lossy(b);
                let mut parts: Vec<&str> = text.split(['\r', '\n']).collect();
                // Java's split("[\r\n]+"): runs of separators are one, and
                // empty strings at the end are dropped.
                while parts.last() == Some(&"") {
                    parts.pop();
                }
                let mut first = true;
                for p in parts {
                    if p.is_empty() && !first {
                        continue;
                    }
                    first = false;
                    self.out.line(p);
                }
                self.out.indent(-1);
            }
            A::LineNumberTable(v) => {
                self.out.line("LineNumberTable:");
                self.out.indent(1);
                for l in v {
                    self.out.line(&format!("line {}: {}", l.line, l.start_pc));
                }
                self.out.indent(-1);
            }
            A::LocalVariableTable(v) => self.locals("LocalVariableTable:", v),
            A::LocalVariableTypeTable(v) => {
                self.locals("LocalVariableTypeTable:", v)
            }
            A::RuntimeVisibleAnnotations(v) => {
                self.annotation_list("RuntimeVisibleAnnotations:", v)
            }
            A::RuntimeInvisibleAnnotations(v) => {
                self.annotation_list("RuntimeInvisibleAnnotations:", v)
            }
            A::RuntimeVisibleParameterAnnotations(v) => self
                .parameter_annotations(
                    "RuntimeVisibleParameterAnnotations:",
                    v,
                ),
            A::RuntimeInvisibleParameterAnnotations(v) => self
                .parameter_annotations(
                    "RuntimeInvisibleParameterAnnotations:",
                    v,
                ),
            A::RuntimeVisibleTypeAnnotations(v) => {
                self.type_annotations("RuntimeVisibleTypeAnnotations:", v)
            }
            A::RuntimeInvisibleTypeAnnotations(v) => {
                self.type_annotations("RuntimeInvisibleTypeAnnotations:", v)
            }
            A::AnnotationDefault(v) => {
                self.out.line("AnnotationDefault:");
                self.out.indent(1);
                self.out.print("default_value: ");
                let s = self.element_value(v);
                self.out.print(&s);
                self.out.println();
                self.out.indent(1);
                self.write_value(v);
                self.out.indent(-1);
                self.out.indent(-1);
                self.out.println();
            }
            A::BootstrapMethods(v) => {
                self.out.line("BootstrapMethods:");
                for (i, b) in v.iter().enumerate() {
                    self.out.indent(1);
                    let m = self.string_value(b.method);
                    self.out.line(&format!("{i}: #{} {m}", b.method));
                    self.out.indent(1);
                    self.out.line("Method arguments:");
                    self.out.indent(1);
                    for &a in &b.args {
                        let s = self.string_value(a);
                        self.out.line(&format!("#{a} {s}"));
                    }
                    self.out.indent(-3);
                }
            }
            A::MethodParameters(v) => {
                self.out.line("MethodParameters:");
                self.out.indent(1);
                self.out.line(&format!("{:<31}{}", "Name", "Flags"));
                for p in v {
                    let name = if p.name != 0 {
                        self.string_value(p.name)
                    } else {
                        "<no name>".into()
                    };
                    let mut flags = String::new();
                    if p.access & access::FINAL != 0 {
                        flags += "final ";
                    }
                    if p.access & access::MANDATED != 0 {
                        flags += "mandated ";
                    }
                    if p.access & access::SYNTHETIC != 0 {
                        flags += "synthetic";
                    }
                    self.out.line(&format!("{name:<31}{flags}"));
                }
                self.out.indent(-1);
            }
            A::NestHost(i) => {
                let c = self.constant(*i);
                self.out.line(&format!("NestHost: {c}"));
            }
            A::NestMembers(v) => self.class_list("NestMembers:", v),
            A::PermittedSubclasses(v) => {
                self.class_list("PermittedSubclasses:", v)
            }
            A::Record(components) => {
                self.out.line("Record:");
                self.out.indent(1);
                for rc in components {
                    let ty = self.field_type(rc.descriptor, &rc.attributes);
                    let name = self.utf8(rc.name).to_string();
                    let desc = self.utf8(rc.descriptor).to_string();
                    self.out.print(&format!("{ty} {name};"));
                    self.out.println();
                    self.out.indent(1);
                    self.out.line(&format!("descriptor: {desc}"));
                    self.attributes(&rc.attributes, None);
                    self.out.println();
                    self.out.indent(-1);
                }
                self.out.indent(-1);
            }
            A::Other { name, bytes } => {
                // AttributeWriter.visitDefault: name, length, hex dump.
                let n = self.utf8(*name).to_string();
                self.out.print("  ");
                self.out
                    .print(&format!("{n}: length = 0x{:X}", bytes.len()));
                self.out.println();
                self.out.print("   ");
                for (k, b) in bytes.iter().enumerate() {
                    self.out.print(&format!("{b:02X}"));
                    if k % 16 == 15 {
                        self.out.println();
                        self.out.print("   ");
                    } else {
                        self.out.print(" ");
                    }
                }
                self.out.println();
            }
        }
    }

    fn class_list(&mut self, title: &str, v: &[u16]) {
        self.out.line(title);
        self.out.indent(1);
        for &i in v {
            let s = self.string_value(i);
            self.out.line(&s);
        }
        self.out.indent(-1);
    }

    fn locals(&mut self, title: &str, v: &[LocalVariable]) {
        self.out.line(title);
        self.out.indent(1);
        self.out.line("Start  Length  Slot  Name   Signature");
        for l in v {
            let name = self.string_value(l.name);
            let desc = self.string_value(l.descriptor);
            self.out.line(&format!(
                "{:5} {:7} {:5} {:>5}   {}",
                l.start_pc, l.length, l.slot, name, desc
            ));
        }
        self.out.indent(-1);
    }

    /// CodeWriter.write: the header, the instructions, the exception
    /// table, then the Code attribute's own attributes.
    fn code(&mut self, c: &Code, method: Option<&Member>) {
        self.out.line("Code:");
        self.out.indent(1);
        let args = method.map_or("???".to_string(), |m| {
            let d = descriptor::method(self.utf8(m.descriptor));
            let this = usize::from(m.access & access::STATIC == 0);
            d.map_or("???".into(), |d| (d.params.len() + this).to_string())
        });
        self.out.line(&format!(
            "stack={}, locals={}, args_size={args}",
            c.max_stack, c.max_locals
        ));
        for insn in bytecode::instructions(&c.code) {
            match insn {
                Ok(i) => self.instruction(&i),
                Err((pc, _)) => {
                    self.out
                        .line(&format!("Error: error at or after byte {pc}"));
                    break;
                }
            }
        }
        if !c.handlers.is_empty() {
            self.out.line("Exception table:");
            self.out.indent(1);
            self.out.line(" from    to  target type");
            for h in &c.handlers {
                let t = if h.catch_type == 0 {
                    "any".to_string()
                } else {
                    format!("Class {}", self.string_value(h.catch_type))
                };
                self.out.print(&format!(
                    " {:5} {:5} {:5}",
                    h.start_pc, h.end_pc, h.handler_pc
                ));
                self.out.print("   ");
                self.out.line(&t);
            }
            self.out.indent(-1);
        }
        self.attributes(&c.attributes, method);
        self.out.indent(-1);
    }

    fn instruction(&mut self, i: &bytecode::Instruction) {
        let name = bytecode::mnemonic(i.opcode).unwrap_or("???");
        let name = if i.wide {
            format!("{name}_w")
        } else {
            name.to_string()
        };
        self.out.print(&format!("{:4}: {name:<13} ", i.pc));
        let pc = i.pc as i64;
        match &i.operand {
            Operand::None => {}
            Operand::ArrayType(t) => {
                let n = match t {
                    4 => "boolean",
                    5 => "char",
                    6 => "float",
                    7 => "double",
                    8 => "byte",
                    9 => "short",
                    10 => "int",
                    11 => "long",
                    _ => "null",
                };
                self.out.print(&format!(" {n}"));
            }
            Operand::Branch(off) => {
                self.out.print(&(pc + i64::from(*off)).to_string())
            }
            Operand::Cp(idx) => {
                let c = self.constant(*idx);
                self.out.print(&format!("#{idx}"));
                self.out.tab();
                self.out.print(&format!("// {c}"));
            }
            Operand::CpByte(idx, v) => {
                let c = self.constant(*idx);
                self.out.print(&format!("#{idx},  {v}"));
                self.out.tab();
                self.out.print(&format!("// {c}"));
            }
            Operand::Local(n) => self.out.print(&n.to_string()),
            Operand::LocalConst(n, v) => self.out.print(&format!("{n}, {v}")),
            Operand::Int(v) => self.out.print(&v.to_string()),
            Operand::LookupSwitch { default, pairs } => {
                self.out.print(&format!("{{ // {}", pairs.len()));
                self.out.indent(3);
                for (m, off) in pairs {
                    self.out
                        .print(&format!("\n{m:12}: {}", pc + i64::from(*off)));
                }
                let d = pc + i64::from(*default);
                self.out.print(&format!("\n     default: {d}\n}}"));
                self.out.indent(-3);
            }
            Operand::TableSwitch {
                default,
                low,
                high,
                offsets,
            } => {
                self.out.print(&format!("{{ // {low} to {high}"));
                self.out.indent(3);
                for (k, off) in offsets.iter().enumerate() {
                    let m = i64::from(*low) + k as i64;
                    self.out
                        .print(&format!("\n{m:12}: {}", pc + i64::from(*off)));
                }
                let d = pc + i64::from(*default);
                self.out.print(&format!("\n     default: {d}\n}}"));
                self.out.indent(-3);
            }
        }
        self.out.println();
    }

    fn stack_map(&mut self, frames: &[Frame]) {
        self.out.line(&format!(
            "StackMapTable: number_of_entries = {}",
            frames.len()
        ));
        self.out.indent(1);
        for f in frames {
            let what = match (&f.kind, f.frame_type) {
                (FrameKind::Same, 251) => "/* same_frame_extended */",
                (FrameKind::Same, _) => "/* same */",
                (FrameKind::SameLocals1Stack(_), 247) => {
                    "/* same_locals_1_stack_item_frame_extended */"
                }
                (FrameKind::SameLocals1Stack(_), _) => {
                    "/* same_locals_1_stack_item */"
                }
                (FrameKind::Chop(_), _) => "/* chop */",
                (FrameKind::Append(_), _) => "/* append */",
                (FrameKind::Full { .. }, _) => "/* full_frame */",
            };
            self.out
                .line(&format!("frame_type = {} {what}", f.frame_type));
            self.out.indent(1);
            let delta = format!("offset_delta = {}", f.offset_delta);
            match &f.kind {
                FrameKind::Same => {
                    if f.frame_type == 251 {
                        self.out.line(&delta);
                    }
                }
                FrameKind::SameLocals1Stack(t) => {
                    if f.frame_type == 247 {
                        self.out.line(&delta);
                    }
                    self.vtypes("stack", std::slice::from_ref(t));
                }
                FrameKind::Chop(_) => self.out.line(&delta),
                FrameKind::Append(l) => {
                    self.out.line(&delta);
                    self.vtypes("locals", l);
                }
                FrameKind::Full { locals, stack } => {
                    self.out.line(&delta);
                    self.vtypes("locals", locals);
                    self.vtypes("stack", stack);
                }
            }
            self.out.indent(-1);
        }
        self.out.indent(-1);
    }

    fn vtypes(&mut self, name: &str, v: &[VType]) {
        let mut s = format!("{name} = [");
        for (k, t) in v.iter().enumerate() {
            s += " ";
            s += &match t {
                VType::Top => "top".to_string(),
                VType::Integer => "int".into(),
                VType::Float => "float".into(),
                VType::Double => "double".into(),
                VType::Long => "long".into(),
                VType::Null => "null".into(),
                VType::UninitializedThis => "this".into(),
                VType::Object(i) => self.constant(*i),
                VType::Uninitialized(off) => format!("uninitialized {off}"),
            };
            s += if k + 1 == v.len() { " " } else { "," };
        }
        s += "]";
        self.out.line(&s);
    }

    fn annotation_list(&mut self, title: &str, v: &[Annotation]) {
        self.out.line(title);
        self.out.indent(1);
        for (i, a) in v.iter().enumerate() {
            self.out.print(&format!("{i}: "));
            self.write_annotation(a);
            self.out.println();
        }
        self.out.indent(-1);
    }

    fn parameter_annotations(&mut self, title: &str, v: &[Vec<Annotation>]) {
        self.out.line(title);
        self.out.indent(1);
        for (p, list) in v.iter().enumerate() {
            self.out.line(&format!("parameter {p}: "));
            self.out.indent(1);
            for (i, a) in list.iter().enumerate() {
                self.out.print(&format!("{i}: "));
                self.write_annotation(a);
                self.out.println();
            }
            self.out.indent(-1);
        }
        self.out.indent(-1);
    }

    fn type_annotations(&mut self, title: &str, v: &[TypeAnnotation]) {
        self.out.line(title);
        self.out.indent(1);
        for (i, t) in v.iter().enumerate() {
            self.out.print(&format!("{i}: "));
            let a = self.annotation_short(&t.annotation);
            let pos = type_position(t);
            self.out.print(&format!("{a}: {pos}"));
            self.out.println();
            self.out.indent(1);
            self.annotation_long(&t.annotation);
            self.out.indent(-1);
            self.out.println();
        }
        self.out.indent(-1);
    }

    /// AnnotationWriter.write(annotation): the indexes, then the values.
    fn write_annotation(&mut self, a: &Annotation) {
        let s = self.annotation_short(a);
        self.out.print(&s);
        self.out.println();
        self.out.indent(1);
        self.annotation_long(a);
        self.out.indent(-1);
    }

    fn write_value(&mut self, v: &ElementValue) {
        match v {
            ElementValue::Const { tag, index } => {
                let s = self.constant_value(*tag, *index);
                self.out.print(&s);
            }
            ElementValue::Enum {
                type_name,
                const_name,
            } => {
                let s = format!(
                    "{}.{}",
                    self.string_value(*type_name),
                    self.string_value(*const_name)
                );
                self.out.print(&s);
            }
            ElementValue::Class(i) => {
                let s = format!("class {}", self.string_value(*i));
                self.out.print(&s);
            }
            ElementValue::Annotation(a) => {
                self.out.print("@");
                self.annotation_long(a);
            }
            ElementValue::Array(vs) => {
                self.out.print("[");
                for (k, e) in vs.iter().enumerate() {
                    if k > 0 {
                        self.out.print(",");
                    }
                    self.write_value(e);
                }
                self.out.print("]");
            }
        }
    }

    /// `#18(#19=s#20)`: the form with constant pool indexes.
    fn annotation_short(&self, a: &Annotation) -> String {
        let pairs: Vec<_> = a
            .pairs
            .iter()
            .map(|(n, v)| format!("#{n}={}", self.element_value(v)))
            .collect();
        format!("#{}({})", a.type_index, pairs.join(","))
    }

    /// The resolved form, one element per line. It goes straight to the
    /// line writer because its indentation changes in mid-value.
    fn annotation_long(&mut self, a: &Annotation) {
        let t = self.descriptor_type(a.type_index);
        self.out.print(&t);
        if !a.pairs.is_empty() {
            self.out.line("(");
            self.out.indent(1);
            for (n, v) in &a.pairs {
                let s = format!("{}=", self.string_value(*n));
                self.out.print(&s);
                self.write_value(v);
                self.out.println();
            }
            self.out.indent(-1);
            self.out.print(")");
        }
    }

    fn descriptor_type(&self, i: u16) -> String {
        match descriptor::field(self.utf8(i)) {
            Some(t) => t.to_string(),
            None => format!("#{i}"),
        }
    }

    /// A constant element value, resolved (AnnotationWriter.visitPrimitive).
    fn constant_value(&self, tag: u8, index: u16) -> String {
        let sv = self.string_value(index);
        match tag {
            b'B' => format!("(byte) {sv}"),
            b'C' => {
                let ch: String = match self.cf.pool.get(index) {
                    Some(Constant::Integer(c)) => {
                        jfmt::chars(&[*c as u16]).collect()
                    }
                    _ => format!("#{index}"),
                };
                format!("'{ch}'")
            }
            b'S' => format!("(short) {sv}"),
            b'Z' => match self.cf.pool.get(index) {
                Some(Constant::Integer(0)) => "false".into(),
                Some(Constant::Integer(1)) => "true".into(),
                _ => format!("#{index}"),
            },
            b's' => format!("\"{sv}\""),
            _ => sv,
        }
    }

    /// One element value with constant pool indexes (`s#20`).
    fn element_value(&self, v: &ElementValue) -> String {
        match v {
            ElementValue::Const { tag, index } => {
                format!("{}#{index}", *tag as char)
            }
            ElementValue::Enum {
                type_name,
                const_name,
            } => format!("e#{type_name}.#{const_name}"),
            ElementValue::Class(i) => format!("c#{i}"),
            ElementValue::Annotation(a) => {
                format!("@{}", self.annotation_short(a))
            }
            ElementValue::Array(vs) => {
                let v: Vec<_> =
                    vs.iter().map(|e| self.element_value(e)).collect();
                format!("[{}]", v.join(","))
            }
        }
    }
}

/// TypeAnnotation.Position as AnnotationWriter prints it.
fn type_position(t: &TypeAnnotation) -> String {
    let name = match t.target_type {
        0x00 => "CLASS_TYPE_PARAMETER",
        0x01 => "METHOD_TYPE_PARAMETER",
        0x10 => "CLASS_EXTENDS",
        0x11 => "CLASS_TYPE_PARAMETER_BOUND",
        0x12 => "METHOD_TYPE_PARAMETER_BOUND",
        0x13 => "FIELD",
        0x14 => "METHOD_RETURN",
        0x15 => "METHOD_RECEIVER",
        0x16 => "METHOD_FORMAL_PARAMETER",
        0x17 => "THROWS",
        0x40 => "LOCAL_VARIABLE",
        0x41 => "RESOURCE_VARIABLE",
        0x42 => "EXCEPTION_PARAMETER",
        0x43 => "INSTANCEOF",
        0x44 => "NEW",
        0x45 => "CONSTRUCTOR_REFERENCE",
        0x46 => "METHOD_REFERENCE",
        0x47 => "CAST",
        0x48 => "CONSTRUCTOR_INVOCATION_TYPE_ARGUMENT",
        0x49 => "METHOD_INVOCATION_TYPE_ARGUMENT",
        0x4a => "CONSTRUCTOR_REFERENCE_TYPE_ARGUMENT",
        _ => "METHOD_REFERENCE_TYPE_ARGUMENT",
    };
    let mut s = name.to_string();
    match &t.target {
        Target::TypeParameter(p) | Target::FormalParameter(p) => {
            s += &format!(", param_index={p}")
        }
        Target::Supertype(i) | Target::Throws(i) => {
            s += &format!(", type_index={i}")
        }
        Target::TypeParameterBound { param, bound } => {
            s += &format!(", param_index={param}, bound_index={bound}")
        }
        Target::Empty => {}
        Target::LocalVar(v) => {
            let parts: Vec<_> = v
                .iter()
                .map(|(o, l, i)| format!("start_pc={o}, length={l}, index={i}"))
                .collect();
            s += &format!(", {{{}}}", parts.join("; "));
        }
        Target::Catch(i) => s += &format!(", exception_index={i}"),
        Target::Offset(o) => s += &format!(", offset={o}"),
        Target::TypeArgument { offset, index } => {
            s += &format!(", offset={offset}, type_index={index}")
        }
    }
    if !t.path.is_empty() {
        let steps: Vec<_> = t
            .path
            .iter()
            .map(|&(k, a)| match k {
                0 => "ARRAY".to_string(),
                1 => "INNER_TYPE".into(),
                2 => "WILDCARD".into(),
                _ => format!("TYPE_ARGUMENT({a})"),
            })
            .collect();
        s += &format!(", location=[{}]", steps.join(", "));
    }
    s
}
