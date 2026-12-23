package com.example.demo;

import java.util.List;

public interface Greeter {
    String greet(String name);
}

public enum Status {
    READY,
    DONE;
}

public class Service implements Greeter {
    private int count = 0;

    @Override
    public String greet(String name) {
        return """
            hello
            """;
    }

    public int total() {
        return count + 1;
    }
}
