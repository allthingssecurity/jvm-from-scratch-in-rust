package demo;

import org.springframework.boot.SpringApplication;
import org.springframework.boot.autoconfigure.SpringBootApplication;
import org.springframework.web.bind.annotation.GetMapping;
import org.springframework.web.bind.annotation.RestController;

/** One endpoint: GET /hello answers with a line of text. */
@SpringBootApplication
@RestController
public class HelloApp {
    @GetMapping("/hello")
    public String hello() {
        return "Hello from Spring Boot\n";
    }

    public static void main(String[] args) {
        SpringApplication.run(HelloApp.class, args);
    }
}
