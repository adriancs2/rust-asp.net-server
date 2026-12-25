<%@ Page Title="File upload" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Upload.aspx.cs" Inherits="ClassASPNET.UploadPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="card">
    <div class="field"><asp:Label ID="lblFile" runat="server" AssociatedControlID="fuFile" Text="Text file" /><asp:FileUpload ID="fuFile" runat="server" accept=".txt" /></div>
    <div class="field"><asp:Label ID="lblMany" runat="server" AssociatedControlID="fuMany" Text="Several files" /><asp:FileUpload ID="fuMany" runat="server" AllowMultiple="true" /></div>
    <asp:Button ID="btnUpload" runat="server" Text="Upload" OnClick="btnUpload_Click" />
    <asp:Label ID="lblInfo" runat="server" CssClass="result" Text="No file uploaded." />
</div>
</asp:Content>
