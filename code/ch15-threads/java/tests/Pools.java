import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.Callable;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.ForkJoinPool;
import java.util.concurrent.Future;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.LongAdder;
import java.util.concurrent.locks.LockSupport;
import java.util.stream.IntStream;

// What a server's thread pools use, each checked by its result, not by
// timing or by which thread ran what: a fixed pool, a ThreadPoolExecutor
// with a queue, a scheduled pool, ConcurrentHashMap from many threads,
// CompletableFuture on the common pool and on a pool of our own, a
// parallel stream, invokeAll with a timeout, and the timed waits that
// pools and servers live on.
public class Pools {
    public static void main(String[] args) throws Exception {
        System.out.println("processors: "
            + Runtime.getRuntime().availableProcessors()
            + ", common pool parallelism: "
            + ForkJoinPool.commonPool().getParallelism());

        ExecutorService fixed = Executors.newFixedThreadPool(4);
        List<Future<Long>> sums = new ArrayList<>();
        for (int i = 0; i < 16; i++) {
            final int n = i;
            sums.add(fixed.submit(() -> {
                long s = 0;
                for (int k = 0; k <= 10_000 * n; k++) {
                    s += k;
                }
                return s;
            }));
        }
        long total = 0;
        for (Future<Long> f : sums) {
            total += f.get();
        }
        System.out.println("fixed pool, 16 tasks: " + total);

        ThreadPoolExecutor tpe = new ThreadPoolExecutor(2, 4, 1,
            TimeUnit.SECONDS, new LinkedBlockingQueue<>());
        AtomicInteger ran = new AtomicInteger();
        CountDownLatch done = new CountDownLatch(100);
        for (int i = 0; i < 100; i++) {
            tpe.execute(() -> {
                ran.incrementAndGet();
                done.countDown();
            });
        }
        System.out.println("ThreadPoolExecutor: "
            + done.await(10, TimeUnit.SECONDS) + ", " + ran.get()
            + " tasks, completed " + waitCompleted(tpe, 100));

        ConcurrentHashMap<Integer, LongAdder> map = new ConcurrentHashMap<>();
        CountDownLatch writers = new CountDownLatch(4);
        for (int w = 0; w < 4; w++) {
            fixed.execute(() -> {
                for (int i = 0; i < 20_000; i++) {
                    map.computeIfAbsent(i % 1000, k -> new LongAdder())
                        .increment();
                }
                writers.countDown();
            });
        }
        writers.await();
        long count = map.values().stream().mapToLong(LongAdder::sum).sum();
        System.out.println("ConcurrentHashMap: " + map.size() + " keys, "
            + count + " increments");

        ScheduledExecutorService sched = Executors.newScheduledThreadPool(2);
        long t0 = System.nanoTime();
        ScheduledFuture<String> later =
            sched.schedule(() -> "scheduled", 50, TimeUnit.MILLISECONDS);
        AtomicInteger ticks = new AtomicInteger();
        ScheduledFuture<?> rate = sched.scheduleAtFixedRate(
            ticks::incrementAndGet, 0, 10, TimeUnit.MILLISECONDS);
        String s = later.get();
        long waited = (System.nanoTime() - t0) / 1_000_000;
        while (ticks.get() < 5) {
            Thread.sleep(5);
        }
        rate.cancel(false);
        System.out.println("ScheduledThreadPoolExecutor: " + s
            + " after at least 50 ms: " + (waited >= 50) + ", ticks >= 5");

        CompletableFuture<Integer> common = CompletableFuture
            .supplyAsync(() -> 6).thenApply(x -> x * 7);
        CompletableFuture<String> own = CompletableFuture
            .supplyAsync(() -> "own", fixed).thenApply(x -> x + " pool");
        System.out.println("CompletableFuture: " + common.join() + ", "
            + own.join());

        long parallel = IntStream.range(0, 1_000_000).parallel()
            .asLongStream().sum();
        long forkJoin = ForkJoinPool.commonPool()
            .submit(() -> IntStream.rangeClosed(1, 1000).parallel().sum())
            .get();
        System.out.println("parallel stream: " + parallel + ", "
            + forkJoin);

        List<Callable<String>> calls = new ArrayList<>();
        calls.add(() -> "quick");
        calls.add(() -> {
            Thread.sleep(10_000);
            return "slow";
        });
        List<Future<String>> results =
            fixed.invokeAll(calls, 200, TimeUnit.MILLISECONDS);
        System.out.println("invokeAll with a timeout: "
            + results.get(0).get() + ", second cancelled "
            + results.get(1).isCancelled());

        Object lock = new Object();
        long a = System.nanoTime();
        synchronized (lock) {
            lock.wait(30);
        }
        long b = System.nanoTime();
        LockSupport.parkNanos(30_000_000);
        long c = System.nanoTime();
        Thread.sleep(30);
        long d = System.nanoTime();
        System.out.println("timed waits of 30 ms: wait " + ((b - a) >= 29_000_000)
            + ", parkNanos " + ((c - b) >= 29_000_000) + ", sleep "
            + ((d - c) >= 29_000_000));

        Thread waiter = new Thread(() -> {
            try {
                Thread.sleep(60_000);
                System.out.println("not interrupted");
            } catch (InterruptedException e) {
                System.out.println("interrupted while sleeping");
            }
        }, "sleeper");
        waiter.start();
        waiter.interrupt();
        waiter.join();

        fixed.shutdown();
        tpe.shutdown();
        sched.shutdown();
        System.out.println("terminated: "
            + fixed.awaitTermination(10, TimeUnit.SECONDS) + " "
            + tpe.awaitTermination(10, TimeUnit.SECONDS) + " "
            + sched.awaitTermination(10, TimeUnit.SECONDS));
    }

    static boolean waitCompleted(ThreadPoolExecutor tpe, long n)
            throws InterruptedException {
        for (int i = 0; i < 1000 && tpe.getCompletedTaskCount() < n; i++) {
            Thread.sleep(1);
        }
        return tpe.getCompletedTaskCount() == n;
    }
}
