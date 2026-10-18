-- Stripe PlotPoints purchases.

-- One purchase ledger row per Checkout Session: webhook retries insert with
-- ON CONFLICT DO NOTHING and only credit the balance when a row went in.
CREATE UNIQUE INDEX pp_ledger_purchase_ref ON pp_ledger (ref) WHERE reason = 0;

-- Completed purchases, so a refund (which only names the PaymentIntent) can be traced back
-- to the user and the points it bought.
CREATE TABLE stripe_purchases (
    session_id      text PRIMARY KEY,                  -- Checkout Session id, = pp_ledger.ref
    payment_intent  text UNIQUE,
    user_id         bigint NOT NULL REFERENCES users,
    points          int NOT NULL CHECK (points > 0),
    amount          int NOT NULL CHECK (amount > 0),   -- in the currency's minor unit
    refunded_points int NOT NULL DEFAULT 0,            -- taken back from the balance
    flagged_points  int NOT NULL DEFAULT 0,            -- refunded, but already spent: for an admin
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX stripe_purchases_user ON stripe_purchases (user_id);
