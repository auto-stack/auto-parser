# Multi-Language Markdown Matrix

Overview paragraph with `inline` code and a divider below.

---

> Quote block across mainstream languages.

## Python

```py
def add(a: int, b: int) -> int:
    return a + b
```

## C

```c
int answer(void) {
    return 42;
}
```

## C++

```c++
namespace demo {
class Counter {
public:
    int get() const { return 1; }
};
}
```

## Rust

```rs
pub fn greet(name: &str) -> bool {
    true
}
```

## TypeScript

```ts
export function scale(x: number): number {
    return x * 2;
}
```

## Go

```go
package demo
func ping() int {
    return 1
}
```

## Lua

```lua
local function double(x)
    return x + x
end
```

## Shell

```bash
greet() {
    echo "hello"
}
```

## Java

```java
public class App {
    public int value() {
        return 7;
    }
}
```

## Dockerfile

~~~docker
FROM alpine:3.20 AS run
ENV MODE=prod
WORKDIR /app
~~~

## Data Formats

```json
{"ok": true, "count": 3}
```

```postgres
SELECT id FROM docs WHERE active = true;
```

```yml
service:
  name: "api"
  port: 8080
```
