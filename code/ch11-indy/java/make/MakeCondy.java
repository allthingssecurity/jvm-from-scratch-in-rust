import java.lang.invoke.MethodHandles;
import java.nio.file.Files;
import java.nio.file.Path;
import jdk.internal.org.objectweb.asm.ClassWriter;
import jdk.internal.org.objectweb.asm.ConstantDynamic;
import jdk.internal.org.objectweb.asm.Handle;
import jdk.internal.org.objectweb.asm.MethodVisitor;
import static jdk.internal.org.objectweb.asm.Opcodes.*;

// javac never writes CONSTANT_Dynamic, so this program writes two class
// files that use it, with the ASM copy inside the JDK:
//   Condy: ldc of an int, a long and a String computed by bootstrap
//          methods, each run once however often the ldc runs;
//   CondyFails: ldc of a constant whose bootstrap method throws, twice
//          (JVMS 5.4.3: the second attempt fails as the first did).
// Run on HotSpot: java --add-exports
//   java.base/jdk.internal.org.objectweb.asm=ALL-UNNAMED MakeCondy DIR
public class MakeCondy {
    static final String BSM_DESC = "(Ljava/lang/invoke/MethodHandles$Lookup;"
        + "Ljava/lang/String;Ljava/lang/Class;)Ljava/lang/Object;";

    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]);
        Files.createDirectories(dir);
        Files.write(dir.resolve("Condy.class"), condy());
        Files.write(dir.resolve("CondyFails.class"), fails());
    }

    static ClassWriter start(String name) {
        ClassWriter cw = new ClassWriter(ClassWriter.COMPUTE_FRAMES
            | ClassWriter.COMPUTE_MAXS);
        cw.visit(V21, ACC_PUBLIC | ACC_SUPER, name, null,
            "java/lang/Object", null);
        return cw;
    }

    static ConstantDynamic constant(String owner, String name, String desc,
                                    String bsm) {
        Handle h = new Handle(H_INVOKESTATIC, owner, bsm, BSM_DESC, false);
        return new ConstantDynamic(name, desc, h);
    }

    static void println(MethodVisitor mv, String desc) {
        mv.visitFieldInsn(GETSTATIC, "java/lang/System", "out",
            "Ljava/io/PrintStream;");
        mv.visitInsn(SWAP);
        mv.visitMethodInsn(INVOKEVIRTUAL, "java/io/PrintStream", "println",
            "(" + desc + ")V", false);
    }

    // A bootstrap method that says it ran and returns `value`.
    static void bootstrap(ClassWriter cw, String name, Object value) {
        MethodVisitor mv = cw.visitMethod(ACC_STATIC, name, BSM_DESC, null,
            null);
        mv.visitCode();
        mv.visitLdcInsn("bootstrap " + name + " runs");
        println(mv, "Ljava/lang/String;");
        mv.visitLdcInsn(value);
        if (value instanceof Integer) {
            mv.visitMethodInsn(INVOKESTATIC, "java/lang/Integer", "valueOf",
                "(I)Ljava/lang/Integer;", false);
        } else if (value instanceof Long) {
            mv.visitMethodInsn(INVOKESTATIC, "java/lang/Long", "valueOf",
                "(J)Ljava/lang/Long;", false);
        }
        mv.visitInsn(ARETURN);
        mv.visitMaxs(0, 0);
        mv.visitEnd();
    }

    static byte[] condy() {
        ClassWriter cw = start("Condy");
        bootstrap(cw, "answer", 42);
        bootstrap(cw, "big", 1L << 40);
        bootstrap(cw, "word", "computed once");
        MethodVisitor mv = cw.visitMethod(ACC_PUBLIC | ACC_STATIC, "main",
            "([Ljava/lang/String;)V", null, null);
        mv.visitCode();
        // for (int i = 0; i < 2; i++) { println(answer); println(big);
        //                               println(word); }
        mv.visitInsn(ICONST_0);
        mv.visitVarInsn(ISTORE, 1);
        jdk.internal.org.objectweb.asm.Label top =
            new jdk.internal.org.objectweb.asm.Label();
        mv.visitLabel(top);
        mv.visitLdcInsn(constant("Condy", "answer", "I", "answer"));
        println(mv, "I");
        mv.visitLdcInsn(constant("Condy", "big", "J", "big"));
        mv.visitFieldInsn(GETSTATIC, "java/lang/System", "out",
            "Ljava/io/PrintStream;");
        mv.visitInsn(DUP_X2);
        mv.visitInsn(POP);
        mv.visitMethodInsn(INVOKEVIRTUAL, "java/io/PrintStream", "println",
            "(J)V", false);
        mv.visitLdcInsn(constant("Condy", "word", "Ljava/lang/String;",
            "word"));
        println(mv, "Ljava/lang/String;");
        mv.visitIincInsn(1, 1);
        mv.visitVarInsn(ILOAD, 1);
        mv.visitInsn(ICONST_2);
        mv.visitJumpInsn(IF_ICMPLT, top);
        mv.visitInsn(RETURN);
        mv.visitMaxs(0, 0);
        mv.visitEnd();
        cw.visitEnd();
        return cw.toByteArray();
    }

    static byte[] fails() {
        ClassWriter cw = start("CondyFails");
        MethodVisitor bsm = cw.visitMethod(ACC_STATIC, "broken", BSM_DESC,
            null, null);
        bsm.visitCode();
        bsm.visitLdcInsn("bootstrap broken runs");
        println(bsm, "Ljava/lang/String;");
        bsm.visitTypeInsn(NEW, "java/lang/IllegalStateException");
        bsm.visitInsn(DUP);
        bsm.visitLdcInsn("no constant today");
        bsm.visitMethodInsn(INVOKESPECIAL, "java/lang/IllegalStateException",
            "<init>", "(Ljava/lang/String;)V", false);
        bsm.visitInsn(ATHROW);
        bsm.visitMaxs(0, 0);
        bsm.visitEnd();
        MethodVisitor mv = cw.visitMethod(ACC_PUBLIC | ACC_STATIC, "main",
            "([Ljava/lang/String;)V", null, null);
        mv.visitCode();
        // twice: try { println(ldc broken) }
        //        catch (Error e) { println(e); println(e.getCause()); }
        for (int i = 0; i < 2; i++) {
            jdk.internal.org.objectweb.asm.Label start =
                new jdk.internal.org.objectweb.asm.Label();
            jdk.internal.org.objectweb.asm.Label end =
                new jdk.internal.org.objectweb.asm.Label();
            jdk.internal.org.objectweb.asm.Label handler =
                new jdk.internal.org.objectweb.asm.Label();
            jdk.internal.org.objectweb.asm.Label next =
                new jdk.internal.org.objectweb.asm.Label();
            mv.visitTryCatchBlock(start, end, handler, "java/lang/Error");
            mv.visitLabel(start);
            mv.visitLdcInsn(constant("CondyFails", "c", "Ljava/lang/String;",
                "broken"));
            println(mv, "Ljava/lang/String;");
            mv.visitLabel(end);
            mv.visitJumpInsn(GOTO, next);
            mv.visitLabel(handler);
            mv.visitInsn(DUP);
            println(mv, "Ljava/lang/Object;");
            mv.visitMethodInsn(INVOKEVIRTUAL, "java/lang/Throwable",
                "getCause", "()Ljava/lang/Throwable;", false);
            println(mv, "Ljava/lang/Object;");
            mv.visitLabel(next);
        }
        mv.visitInsn(RETURN);
        mv.visitMaxs(0, 0);
        mv.visitEnd();
        cw.visitEnd();
        return cw.toByteArray();
    }
}
