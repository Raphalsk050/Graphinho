package com.acme.data;

import java.util.List;
import com.acme.model.*;
import static com.acme.Util.check;

/** Stores users. */
public class Repo extends BaseRepo implements Store<User>, Closeable {
    private static final int LIMIT = 5;
    private List<User> items, extra;

    public Repo(Db db) { super(db); }

    @Override
    public User find(int id) {
        check(id);
        User u = new User(id);
        return this.db.load(u.getId());
    }

    enum Mode { FAST, SLOW }

    interface Listener { void on(Event e); }

    @Test
    void findsUser() { assertNotNull(find(1)); }
}
