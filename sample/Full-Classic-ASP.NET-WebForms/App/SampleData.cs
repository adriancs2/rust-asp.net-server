using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Data;
using System.Linq;

namespace ClassASPNET
{
    [Serializable]
    public class Product
    {
        public int Id { get; set; }
        public string Name { get; set; }
        public string Category { get; set; }
        public decimal Price { get; set; }
        public int Stock { get; set; }
        public bool Discontinued { get; set; }
        public DateTime Released { get; set; }

        public Product Clone()
        {
            return (Product)MemberwiseClone();
        }
    }

    [Serializable]
    public class Employee
    {
        public int Id { get; set; }
        public string FullName { get; set; }
        public string Department { get; set; }
        public double Rating { get; set; }
        public DateTime? LastReview { get; set; }
    }

    /// <summary>
    /// In-memory data with fixed values, so that every runtime renders exactly the same page.
    /// Reset.ashx restores the original rows.
    /// </summary>
    public static class SampleData
    {
        private static readonly object Gate = new object();
        private static List<Product> products;
        private static List<Employee> employees;

        static SampleData()
        {
            Reset();
        }

        public static List<Product> Products { get { return products; } }
        public static List<Employee> Employees { get { return employees; } }

        public static void Reset()
        {
            lock (Gate)
            {
                string[] names =
                {
                    "Aniseed syrup", "Black tea", "Cajun seasoning", "Dried pears", "Earl Grey", "Fennel seed",
                    "Green lentils", "Honey", "Iced coffee", "Jasmine rice", "Kelp noodles", "Lemon curd",
                    "Maple syrup", "Nut mix", "Oat biscuits", "Pepper sauce", "Quinoa"
                };
                string[] categories = { "Condiments", "Beverages", "Condiments", "Produce", "Beverages" };
                products = new List<Product>();
                for (int i = 0; i < names.Length; i++)
                {
                    products.Add(new Product
                    {
                        Id = i + 1,
                        Name = names[i],
                        Category = categories[i % categories.Length],
                        Price = 4.50m + i * 1.25m,
                        Stock = (i * 7) % 40,
                        Discontinued = i % 6 == 5,
                        Released = new DateTime(2024, 1, 15).AddDays(i * 11)
                    });
                }

                employees = new List<Employee>
                {
                    new Employee { Id = 1, FullName = "Nancy Davolio", Department = "Sales", Rating = 4.5, LastReview = new DateTime(2025, 3, 4) },
                    new Employee { Id = 2, FullName = "Andrew Fuller", Department = "Management", Rating = 4.75, LastReview = null },
                    new Employee { Id = 3, FullName = "Janet Leverling", Department = "Sales", Rating = 3.9, LastReview = new DateTime(2025, 6, 18) },
                    new Employee { Id = 4, FullName = "Margaret Peacock", Department = "Support", Rating = 4.2, LastReview = new DateTime(2024, 12, 1) }
                };
            }
        }

        public static DataTable EmployeeTable()
        {
            DataTable table = new DataTable("Employees");
            table.Columns.Add("Id", typeof(int));
            table.Columns.Add("FullName", typeof(string));
            table.Columns.Add("Department", typeof(string));
            table.Columns.Add("Rating", typeof(double));
            foreach (Employee e in employees)
                table.Rows.Add(e.Id, e.FullName, e.Department, e.Rating);
            return table;
        }
    }

    /// <summary>Business object used by the ObjectDataSource pages.</summary>
    [DataObject]
    public class ProductRepository
    {
        [DataObjectMethod(DataObjectMethodType.Select, true)]
        public List<Product> GetProducts(string sortExpression, int startRowIndex, int maximumRows)
        {
            IEnumerable<Product> query = Sort(SampleData.Products, sortExpression);
            query = query.Skip(startRowIndex);
            if (maximumRows > 0)
                query = query.Take(maximumRows);
            return query.Select(p => p.Clone()).ToList();
        }

        public int CountProducts()
        {
            return SampleData.Products.Count;
        }

        public List<Product> GetAll()
        {
            return SampleData.Products.Select(p => p.Clone()).ToList();
        }

        public List<Product> GetByCategory(string category)
        {
            return SampleData.Products
                .Where(p => string.IsNullOrEmpty(category) || p.Category == category)
                .OrderBy(p => p.Name)
                .ToList();
        }

        public List<string> GetCategories()
        {
            return SampleData.Products.Select(p => p.Category).Distinct().OrderBy(c => c).ToList();
        }

        public Product GetProduct(int id)
        {
            Product match = SampleData.Products.FirstOrDefault(p => p.Id == id);
            return match == null ? null : match.Clone();
        }

        [DataObjectMethod(DataObjectMethodType.Update, true)]
        public int UpdateProduct(Product product)
        {
            Product existing = SampleData.Products.Find(p => p.Id == product.Id);
            if (existing == null)
                return 0;
            existing.Name = product.Name;
            existing.Category = product.Category;
            existing.Price = product.Price;
            existing.Stock = product.Stock;
            existing.Discontinued = product.Discontinued;
            return 1;
        }

        [DataObjectMethod(DataObjectMethodType.Insert, true)]
        public int InsertProduct(Product product)
        {
            product.Id = SampleData.Products.Max(p => p.Id) + 1;
            if (product.Released == DateTime.MinValue)
                product.Released = new DateTime(2025, 1, 1);
            SampleData.Products.Add(product);
            return product.Id;
        }

        [DataObjectMethod(DataObjectMethodType.Delete, true)]
        public int DeleteProduct(Product product)
        {
            return SampleData.Products.RemoveAll(p => p.Id == product.Id);
        }

        private static IEnumerable<Product> Sort(IEnumerable<Product> source, string expression)
        {
            if (string.IsNullOrEmpty(expression))
                return source;
            bool descending = expression.EndsWith(" DESC", StringComparison.OrdinalIgnoreCase);
            string column = descending ? expression.Substring(0, expression.Length - 5) : expression;
            Func<Product, object> key;
            switch (column)
            {
                case "Name": key = p => p.Name; break;
                case "Category": key = p => p.Category; break;
                case "Price": key = p => p.Price; break;
                case "Stock": key = p => p.Stock; break;
                case "Released": key = p => p.Released; break;
                default: key = p => p.Id; break;
            }
            return descending ? source.OrderByDescending(key) : source.OrderBy(key);
        }
    }
}
