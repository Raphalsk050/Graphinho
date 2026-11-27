package com.acme.svc

import com.acme.model.{User, Role => R}
import com.acme.util._

/** Handles users. */
class Service(repo: Repo, val name: String) extends Base with Logging {
  private val cache = new Cache[User]()
  var hits: Int = 0

  def find(id: Int): Option[User] = {
    log("find")
    val u = repo.load(id)
    Service.wrap(u)
  }

  override def close(): Unit = repo.flush()
}

object Service {
  val Limit = 5
  def wrap(u: User): Option[User] = Some(u)
  def apply(repo: Repo): Service = new Service(repo, "x")
}

trait Logging { def log(msg: String): Unit = println(msg) }
case class Point(x: Int, y: Int)
sealed trait Mode
case object Fast extends Mode
type Id = Long

class ServiceSpec extends AnyFunSuite {
  test("finds user") { assert(Service(null).find(1).isEmpty) }
}
