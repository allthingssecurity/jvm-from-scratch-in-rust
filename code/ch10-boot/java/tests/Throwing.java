// Exceptions of the JDK's own Throwable: messages, causes, stack traces
// through the JDK's code and through a native method.
public class Throwing {
    static class Problem extends Exception {
        Problem(String msg, Throwable cause) {
            super(msg, cause);
        }
    }

    static int parse(String s) throws Problem {
        try {
            return Integer.parseInt(s);
        } catch (NumberFormatException e) {
            throw new Problem("cannot parse " + s, e);
        }
    }

    public static void main(String[] args) throws Exception {
        try {
            throw new IllegalStateException("state " + 42);
        } catch (IllegalStateException e) {
            System.out.println(e.getMessage() + " / " + e);
        }
        try {
            parse("12x");
        } catch (Problem p) {
            p.printStackTrace();
        }
        try {
            System.arraycopy(new int[3], 0, new int[2], 0, 3);
        } catch (ArrayIndexOutOfBoundsException e) {
            e.printStackTrace();
        }
        try {
            String s = args.length > 5 ? "x" : null;
            s.length();
        } catch (NullPointerException e) {
            System.out.println(e.getMessage());
            System.out.println(e.getStackTrace()[0].getMethodName());
        }
        Object[] objs = new Integer[1];
        try {
            objs[0] = "no";
        } catch (ArrayStoreException e) {
            System.out.println(e);
        }
        java.util.List<Integer> list = java.util.List.of(1, 2);
        list.add(3);
    }
}
