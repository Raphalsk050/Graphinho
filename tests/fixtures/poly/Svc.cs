using System;
using Acme.Data;

namespace Acme.Services
{
    /// <summary>Order logic.</summary>
    public class OrderService : BaseService, IOrderService
    {
        private readonly IRepo _repo;
        public int Count { get; set; }
        public const int Max = 3;

        public OrderService(IRepo repo) { _repo = repo; }

        public Order Place(Cart cart)
        {
            var o = new Order(cart);
            _repo.Save(o);
            Validate(o);
            return o;
        }

        [Fact]
        public void PlacesOrder() { Assert.NotNull(Place(null)); }
    }

    public enum Status { Open, Closed }
    public interface IOrderService { Order Place(Cart cart); }
}
