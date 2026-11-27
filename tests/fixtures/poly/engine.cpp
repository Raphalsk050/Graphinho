#include "engine.hpp"
namespace eng {
static int g_local = 0;
Engine::Engine(int n) : count_(n) {}
void Engine::run(const Vec& v) {
    helper(SQR(2));
    Point p = make_point(v.x);
    auto e = new Engine(1);
    this->count();
    eng::helper(Mode::Fast);
}
int helper(int a) { return a + MAX_ITEMS; }
}
