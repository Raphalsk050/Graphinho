package com.acme.store

import com.acme.model.Item
import com.acme.util.*

/** Keeps items. */
open class Store(private val repo: Repo, val name: String) : Base(), Closeable {
    private val items = mutableListOf<Item>()
    var count: Int = 0

    constructor(repo: Repo) : this(repo, "x")

    override fun close() { repo.flush() }

    fun add(item: Item): Boolean {
        validate(item)
        val w = Wrapper(item)
        return items.add(w.item)
    }

    companion object {
        const val LIMIT = 5
        fun create(): Store = Store(Repo())
    }
}

interface Closeable { fun close() }
object Registry { fun find(id: Int): Store? = null }
enum class Mode { FAST, SLOW }
data class Wrapper(val item: Item)
typealias Id = Long
fun validate(item: Item) { println(item) }
val DEFAULT = 3

class StoreTest {
    @Test
    fun addsItem() { assertTrue(Store.create().add(Item())) }
}
