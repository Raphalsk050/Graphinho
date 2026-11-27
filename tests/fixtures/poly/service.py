"""User service module."""
import os.path as osp
from .models import User, Role as R
from app.db import *

DEFAULT_LIMIT = 10

class Base:
    pass

class UserService(Base, metaclass=Meta):
    """Handles users."""
    retries = 3

    def __init__(self, repo):
        self.repo = repo

    @staticmethod
    def build(repo: "Repo") -> "UserService":
        return UserService(repo)

    def find(self, uid: int) -> User:
        """Find one user."""
        user = self.repo.get(uid)
        return self._wrap(user)

    def _wrap(self, u):
        return User(u, R.ADMIN, osp.join("a"))

def test_find():
    assert UserService.build(None).find(1)
