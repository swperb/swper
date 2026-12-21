namespace Pricing;

public record Line(string Sku, decimal UnitPrice, int Quantity);

public class Cart
{
    private readonly List<Line> _lines = new();

    public IReadOnlyList<Line> Lines => _lines;

    public void Add(string sku, decimal unitPrice, int quantity = 1)
    {
        if (quantity <= 0) throw new ArgumentOutOfRangeException(nameof(quantity), "Quantity must be positive.");
        _lines.Add(new Line(sku, unitPrice, quantity));
    }

    public decimal Subtotal => _lines.Sum(l => l.UnitPrice);

    // 10% off orders of 100.00 or more, rounded to cents.
    public decimal Total
    {
        get
        {
            var subtotal = Subtotal;
            var discount = subtotal > 100m ? subtotal * 0.10m : 0m;
            return Math.Round(subtotal - discount, 2);
        }
    }
}
