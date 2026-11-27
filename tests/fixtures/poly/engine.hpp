#pragma once
#include <vector>
#include "math/vec.h"
#define MAX_ITEMS 16
#define SQR(x) ((x)*(x))

namespace eng {
/// The engine.
class Engine : public Base, private Mixin<int> {
public:
    Engine(int n);
    ~Engine();
    void run(const Vec& v);
    int count() const { return count_; }
private:
    int count_;
    std::vector<Vec> items_;
};
typedef struct { int x; } Point;
using Id = unsigned long;
enum class Mode { Fast, Slow };
int helper(int a);
extern int g_total;
}
