import java.lang.management.ManagementFactory;
import java.lang.management.RuntimeMXBean;
import java.util.TimeZone;

/**
 * What Spring Boot asks before it logs "Started ... (process running
 * for ...)": the pid, the time zone, the console, the JVM's start time
 * and uptime.
 */
public class SystemInfo {
    public static void main(String[] args) {
        ProcessHandle me = ProcessHandle.current();
        System.out.println("pid matches /proc/self: " + (me.pid()
            == Long.parseLong(args[0])));
        System.out.println("alive: " + me.isAlive());
        System.out.println("pid 1 present: "
            + ProcessHandle.of(1).isPresent());
        System.out.println("time zone: " + TimeZone.getDefault().getID());
        System.out.println("console: " + (System.console() != null));
        RuntimeMXBean rt = ManagementFactory.getRuntimeMXBean();
        long age = System.currentTimeMillis() - rt.getStartTime();
        System.out.println("started less than a minute ago: "
            + (age >= 0 && age < 60_000));
        System.out.println("uptime below a minute: "
            + (rt.getUptime() >= 0 && rt.getUptime() < 60_000));
    }
}
