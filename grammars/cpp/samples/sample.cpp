#pragma once
#include <vector>
#include "math.hpp"

#define MAX_ITEMS 64

namespace engine {

enum class Mode {
    Fast,
    Safe
};

class Accumulator {
public:
    int add(int x) {
        return total + x;
    }
    int value() const {
        return total;
    }
private:
    int total = 0;
};

struct Point {
    double x;
    double y;
};

int run_demo(int seed) {
    int acc = seed;
    return acc + 1;
}

}
