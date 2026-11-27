<?php
namespace App\Http;

use App\Models\User;
use App\Services\{Mailer, Log as L};

/** Handles users. */
class UserController extends Controller implements HasName
{
    use Loggable;
    const LIMIT = 5;
    private Mailer $mailer;

    public function __construct(Mailer $m) { $this->mailer = $m; }

    public function show(int $id): User
    {
        $u = User::find($id);
        $this->mailer->send(new Message($u), self::LIMIT);
        helper_fn($u);
        return $u;
    }
}

function helper_fn($x) { return $x; }
