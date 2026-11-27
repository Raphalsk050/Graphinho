import 'dart:async';
import 'package:shop/models/item.dart';
import 'util.dart' as util;

/// A cart.
class Cart extends Base with Loggable implements Closeable {
  final Repo _repo;
  int count = 0;
  static const limit = 5;

  Cart(this._repo);
  Cart.empty() : _repo = Repo();

  Future<bool> add(Item item) async {
    validate(item);
    _repo.save(item);
    return util.check(item);
  }

  int get total => count;
  void _reset() { count = 0; }
}

abstract class Closeable { void close(); }
mixin Loggable { void log(String m) => print(m); }
enum Mode { fast, slow }
typedef Id = int;
extension CartX on Cart { void boost() => _reset(); }
bool validate(Item item) => true;
const defaultLimit = 3;

void main() {
  test('adds', () { expect(Cart.empty().add(Item()), isNotNull); });
}
