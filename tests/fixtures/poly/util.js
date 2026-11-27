const { join, resolve: res } = require('path');
import def from './def.js';

/** Adds. */
function add(a, b) { return a + b; }
class Queue extends Base {
  #items = [];
  size = () => this.#items.length;
  push(x) { this.#items.push(x); return add(1, 2); }
}
const api = { get() { return join('a'); } };
module.exports = { add, Queue };
